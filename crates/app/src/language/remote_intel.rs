//! Explicit per-query consent. Never route a remote document to a local
//! workspace server or send another document after a tab or revision change.
use super::*;
use forge_remote_agent::intel;
use std::process::Command;

pub(crate) struct RemoteRequest {
    origin: Place,
    owner: Weak<()>,
    file: RemoteFile,
    feature: intel::Feature,
}

impl RemoteRequest {
    pub(crate) fn consent(&self) -> &'static str {
        if intel::is_clang(&self.file.path) {
            "含未保存修改，clangd 将读取工程"
        } else {
            "含未保存修改，仅发至远端 CSS 服务"
        }
    }
}

fn command(host: &str) -> Result<Command, String> {
    if host == "fixture"
        && std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-intel"))
    {
        let program = std::env::var_os("FORGETERM_TEST_AGENT")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("缺少本地测试代理")?;
        let mut command = Command::new(program);
        command.arg("--intel-stdio");
        return Ok(command);
    }
    let spec = remote::agent_command(host, remote::AgentOperation::Language)?;
    let mut command = Command::new(spec.program);
    command.args(spec.args);
    Ok(command)
}

impl Workspace {
    // desk_index checks both host and editor owner. Pin that identity across
    // the consent prompt as well as the asynchronous request.
    pub(super) fn live_intel_owner(&self) -> Option<Weak<()>> {
        let shell = self.tabs.get(self.desk_index()?)?;
        let Content::Shell(sh) = &shell.content else {
            return None;
        };
        if sh.term.exited() {
            return None;
        }
        Some(sh.desk.as_deref()?.owner())
    }

    pub(crate) fn ask_intel(&mut self, definition: bool, cx: &mut Context<Self>) {
        let Some(Content::Code(e)) = self.tabs.get(self.active).map(|t| &t.content) else {
            return;
        };
        let Some(file) = e.origin.remote() else {
            return;
        };
        if definition
            && !css_path(&e.origin.language_path())
            && (self.project_for(file).is_some() || !intel::supported(&file.path))
        {
            self.ask_index(index::Op::Definition, cx);
            return;
        }
        if !intel::supported(&file.path) {
            let msg = "远程语言服务支持 CSS、SCSS、Less 和 C/C++ 普通文档";
            if definition {
                self.status = "F12 未就绪（此文件类型不支持）· 见建议浮窗".into();
                self.set_jump_hint(msg, self.current_symbol(), true);
            } else {
                self.status = msg.into();
            }
            return;
        }
        let Some(owner) = self.live_intel_owner() else {
            let msg = "请从仍在线的原 SSH 标签打开文件后再使用远程语言服务";
            if definition {
                self.status = "F12 未就绪（原 SSH 已断开）· 见建议浮窗".into();
                self.set_jump_hint(msg, self.current_symbol(), true);
            } else {
                self.status = msg.into();
            }
            return;
        };
        if self.is_publishing() || e.doc.syntax_input().is_none() {
            let msg = "当前文件超过 1 MiB 或正在写入，暂不支持 clangd 查询";
            if definition {
                self.status = "F12 未就绪（文件过大或写入中）· 见建议浮窗".into();
                self.set_jump_hint(msg, self.current_symbol(), false);
            } else {
                self.status = msg.into();
            }
            return;
        }
        let (feature, label) = if definition {
            (intel::Feature::Definition, "跳转到定义")
        } else {
            (intel::Feature::Completion, "代码补全")
        };
        self.prompt = Some(Prompt {
            mode: Mode::Intel(Box::new(RemoteRequest {
                origin: Place::at(e),
                owner,
                file: file.clone(),
                feature,
            })),
            value: format!("{label}    ·    {}", file.label()),
        });
    }
    pub(crate) fn request_intel(&mut self, request: RemoteRequest, cx: &mut Context<Self>) {
        let RemoteRequest {
            origin,
            owner,
            file,
            feature,
        } = request;
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if !origin.matches(tab) || tab.remote_file() != Some(&file) || self.is_publishing() {
            self.status = "文档已变化，未发送".into();
            return;
        }
        if !self
            .live_intel_owner()
            .is_some_and(|live| live.ptr_eq(&owner))
        {
            self.status = "原 SSH 标签已关闭或切换，未发送".into();
            return;
        }
        let Content::Code(e) = &tab.content else {
            return;
        };
        let Some(input) = e.doc.syntax_input() else {
            return;
        };
        let (_, row, col) = origin.stamp;
        let ticket = self.ticket("远程语言服务查询中…    Esc 取消");
        let cancel = ticket.clone();
        let task = self
            .jobs
            .file_worker
            .submit(Some(ticket.clone()), move |_| {
                let text = input.into_text();
                let answer = intel::query_checked(
                    command(&file.host)?,
                    &file.path,
                    &text,
                    row,
                    col,
                    feature,
                    || cancel.upgrade().is_none(),
                );
                let state = match &answer {
                    Ok(_) if intel::is_clang(&file.path) => Some(intel::ClangdState::Ready),
                    Err(e) => e.clangd,
                    _ => None,
                };
                let result = answer.map_err(|e| e.message).map(|reply| match reply {
                    intel::Reply::Completions(items) => Response::Items(
                        intel::prefix_len(
                            &file.path,
                            text.split('\n').nth(row).unwrap_or_default(),
                            col,
                        ),
                        items,
                    ),
                    intel::Reply::Definition(line, column) => Response::Local(line, column),
                });
                Ok((result, state))
            });
        let rx = match task {
            Ok(rx) => rx,
            Err(err) => {
                self.status = err;
                self.jobs.operation = None;
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let answer = rx
                .recv()
                .await
                .unwrap_or_else(|_| Err("语言服务已中断".into()));
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                if s.tabs.get(s.active).is_some_and(|tab| origin.matches(tab))
                    && s.live_intel_owner().is_some_and(|live| live.ptr_eq(&owner))
                {
                    s.status.clear();
                    let (result, state) = answer.unwrap_or_else(|e| (Err(e), None));
                    if let Some(state) = state {
                        s.set_clangd(state);
                    }
                    s.apply_query(origin, result, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
