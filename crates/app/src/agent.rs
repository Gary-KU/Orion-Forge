//! Run only an explicit search from an existing SFTP project folder. A hit
//! can open only an already validated path through that same file service.
use super::*;
use forge_remote_agent::Report;
use picker::{Choices, Picker};
use std::process::Command;

pub struct Results {
    host: String,
    dir: String,
    query: String,
    pub report: Report,
}
impl Results {
    pub fn title(&self) -> String {
        let scope = if self.report.partial {
            "部分结果"
        } else {
            "搜索结果"
        };
        format!(
            "{scope}   ·   {}   {}   ·   {}",
            self.host, self.dir, self.query
        )
    }
    pub fn label(&self, n: usize) -> (String, String) {
        let hit = &self.report.hits[n];
        (
            format!("{}:{}    {}", hit.path, hit.line, hit.preview),
            "打开".into(),
        )
    }
}

fn command(host: &str) -> Result<Command, String> {
    if host == "fixture"
        && std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--smoke-agent"))
    {
        let program = std::env::var_os("FORGETERM_TEST_AGENT")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("未指定测试代理")?;
        let mut child = Command::new(program);
        child.current_dir(fixture_root()).arg("--stdio");
        return Ok(child);
    }
    let spec = forge_remote::search_agent(host)?;
    let mut child = Command::new(spec.program);
    child.args(spec.args);
    Ok(child)
}

pub(super) fn fixture_root() -> PathBuf {
    std::env::temp_dir().join(format!("ft-agent-ui-{}", std::process::id()))
}

impl Workspace {
    pub fn search_remote(&mut self, panel: Picker, query: String, cx: &mut Context<Self>) {
        let Choices::Files { host, dir, .. } = &panel.items else {
            return;
        };
        if query.trim().is_empty() || query.len() > 256 {
            self.status = "请填写 1 至 256 字节的搜索词".into();
            self.prompt = Some(Prompt {
                mode: Mode::AgentSearch(Box::new(panel)),
                value: query,
            });
            return;
        }
        let (host, dir) = (host.clone(), dir.clone());
        let ticket = self.ticket("正在远程搜索…   Esc 取消");
        let cancel = ticket.clone();
        let rx = self.file_worker.submit(Some(ticket.clone()), move |_| {
            let report = forge_remote_agent::search(command(&host)?, &dir, &query, || {
                cancel.upgrade().is_none()
            })?;
            Ok(Results {
                host,
                dir,
                query,
                report,
            })
        });
        let rx = match rx {
            Ok(rx) => rx,
            Err(e) => {
                self.operation = None;
                self.picker = Some(panel);
                self.status = e;
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv()
                .await
                .unwrap_or_else(|_| Err("远程搜索已停止".into()));
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.operation = None;
                let mut next = panel;
                s.status = match result {
                    Ok(results) if results.report.hits.is_empty() => if results.report.partial {
                        "搜索范围受限，当前未找到匹配项"
                    } else {
                        "可搜索文本中未找到匹配项"
                    }
                    .into(),
                    Ok(results) => {
                        let count = results.report.hits.len();
                        next = Picker::new(Choices::RemoteHits(results));
                        format!("远程搜索   {count} 处匹配   Enter 打开文件")
                    }
                    Err(e) => e,
                };
                s.picker = Some(next);
                cx.notify();
            });
        })
        .detach();
    }
    pub fn jump_remote(&mut self, results: Results, index: usize, cx: &mut Context<Self>) {
        let Some(hit) = results.report.hits.get(index) else {
            return;
        };
        let file = RemoteFile {
            host: results.host,
            path: format!("{}/{}", results.dir, hit.path),
        };
        let location = Some((hit.line as usize - 1, results.query));
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.remote_file() == Some(&file))
        {
            if self.activate_remote(i, self.remote_owner(&file.host)) {
                self.reveal_remote_match(location);
            }
        } else {
            self.read_remote(file, location, cx);
        }
    }
    pub fn reveal_remote_match(&mut self, location: Option<(usize, String)>) {
        let Some((row, query)) = location else { return };
        if let Some(Tab {
            content: Content::Code(editor),
            ..
        }) = self.tabs.get(self.active)
            && row < editor.doc.line_count()
            && editor.doc.line(row).contains(&query)
        {
            self.goto(Some(row));
            self.status = format!("已定位远程文件   行 {}", row + 1);
        } else {
            self.status = "当前文本与搜索结果不符，已保留光标位置".into();
        }
    }
}
