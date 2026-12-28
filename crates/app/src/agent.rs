//! User-initiated remote text search. SFTP's ordinary relative folders keep
//! their original RPC. A mount must be pinned to the live project instead.
use super::*;
use forge_remote::browser::ProjectRoot;
use forge_remote_agent::Report;
use picker::{Choices, Picker};
use std::{process::Command, rc::Weak};

const STALE: &str = "SSH 会话、目录或授权已变化，请在原项目重新搜索";

pub(super) struct Bound {
    project: ProjectRoot,
    dir: String,
    owner: Weak<()>,
    generation: Weak<()>,
}
impl Bound {
    fn current(&self, s: &Workspace) -> bool {
        s.desk_index().is_some_and(|i| {
            matches!(&s.tabs[i].content, Content::Shell(sh) if !sh.term.exited())
                && s.tabs[i].desk().is_some_and(|d| {
                    d.owner().ptr_eq(&self.owner)
                        && d.index.binding_id().ptr_eq(&self.generation)
                        && d.bound_project() == Some(&self.project)
                        && d.folder.as_ref().is_some_and(|f| f.path == self.dir)
                })
        })
    }
}

pub(super) enum Search {
    Files(Picker),
    Mounted(Bound),
}
impl Search {
    pub(super) fn mounted(d: &bridge::Desk, folder: &bridge::Folder) -> Option<Self> {
        let project = d.bound_project()?;
        if !folder.path.starts_with('/') || !project.contains(&folder.path) {
            return None;
        }
        Some(Self::Mounted(Bound {
            project: project.clone(),
            dir: folder.path.clone(),
            owner: d.owner(),
            generation: d.index.binding_id(),
        }))
    }
    pub(super) fn target(&self) -> Option<(&str, &str)> {
        match self {
            Self::Mounted(b) => Some((b.project.host(), &b.dir)),
            Self::Files(p) => match &p.items {
                Choices::Files { host, dir, .. } if dir.starts_with("./") => Some((host, dir)),
                _ => None,
            },
        }
    }
    pub(super) fn cancel(self) -> Option<Picker> {
        match self {
            Self::Files(p) => Some(p),
            Self::Mounted(_) => None,
        }
    }
}

pub struct Results {
    host: String,
    dir: String,
    query: String,
    bound: Option<Box<Bound>>,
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

pub(crate) enum RemoteLocation {
    Line(usize),
    Search(usize, String),
    Definition(usize, String),
}

impl Workspace {
    pub(super) fn search_remote(&mut self, origin: Search, query: String, cx: &mut Context<Self>) {
        let Some((host, dir)) = origin.target() else {
            self.status = STALE.into();
            return;
        };
        if query.trim().is_empty() || query.len() > 256 {
            self.status = "请填写 1 至 256 字节的搜索词".into();
            self.prompt = Some(Prompt {
                mode: Mode::AgentSearch(Box::new(origin)),
                value: query,
            });
            return;
        }
        let project = match &origin {
            Search::Mounted(b) if b.current(self) => Some(b.project.clone()),
            Search::Mounted(_) => {
                self.status = STALE.into();
                return;
            }
            Search::Files(_) => None,
        };
        let (host, dir) = (host.to_owned(), dir.to_owned());
        let ticket = self.ticket("正在远程搜索…   Esc 取消");
        let cancel = ticket.clone();
        // This is a separate exec channel. Never block an interactive SFTP
        // listing or read behind up to 20 seconds of disk traversal.
        let work = cx.background_executor().spawn(async move {
            let stopped = || cancel.upgrade().is_none();
            let report = match project {
                Some(root) => forge_remote_agent::search_project(&root, &dir, &query, stopped),
                None => command(&host)
                    .and_then(|cmd| forge_remote_agent::search(cmd, &dir, &query, stopped)),
            };
            (host, dir, query, report)
        });
        cx.spawn(async move |this, cx| {
            let (host, dir, query, result) = work.await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                cx.notify();
                if matches!(&origin, Search::Mounted(b) if !b.current(s)) {
                    s.status = STALE.into();
                    return;
                }
                if s.prompt.is_some() || s.picker.is_some() {
                    return;
                }
                s.status = match result {
                    Ok(report) if !report.hits.is_empty() => {
                        let count = report.hits.len();
                        let suffix = if report.partial {
                            " · 部分结果，请缩小目录范围"
                        } else {
                            ""
                        };
                        let bound = match origin {
                            Search::Mounted(b) => Some(Box::new(b)),
                            Search::Files(_) => None,
                        };
                        s.picker = Some(Picker::new(Choices::RemoteHits(Results {
                            host,
                            dir,
                            query,
                            bound,
                            report,
                        })));
                        format!("远程搜索   {count} 处匹配{suffix}   Enter 打开文件")
                    }
                    other => {
                        s.picker = origin.cancel();
                        match other {
                            Ok(r) if r.partial => {
                                "部分文件未搜索，当前未找到匹配项，请缩小目录范围".into()
                            }
                            Ok(_) => "可搜索文本中未找到匹配项".into(),
                            Err(e) => e,
                        }
                    }
                };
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
        if let Some(bound) = results.bound
            && (!bound.current(self) || self.project_for(&file).as_ref() != Some(&bound.project))
        {
            self.status = STALE.into();
            return;
        }
        let location = Some(RemoteLocation::Search(hit.line as usize - 1, results.query));
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.remote_file() == Some(&file))
        {
            if self.activate_remote(i, self.remote_owner(&file.host)) {
                self.reveal_remote_match(location);
                self.reveal_active_file_if_enabled(cx);
            }
        } else {
            self.read_remote(file, location, cx);
        }
    }
    pub fn reveal_remote_match(&mut self, location: Option<RemoteLocation>) {
        let Some(location) = location else { return };
        let (row, query, name) = match location {
            RemoteLocation::Line(row) => (row, None, None),
            RemoteLocation::Search(row, q) => (row, Some(q), None),
            RemoteLocation::Definition(row, name) => (row, None, Some(name)),
        };
        if let Some(Tab {
            content: Content::Code(editor),
            ..
        }) = self.tabs.get(self.active)
            && row < editor.doc.line_count()
            && query.is_none_or(|q| editor.doc.line(row).contains(&q))
        {
            self.goto(Some(row));
            if let Some(name) = name
                && let Content::Code(editor) = &mut self.tabs[self.active].content
            {
                editor.mark_definition(Some(&name));
                editor.reveal(self.grid, &self.prefs);
            }
            self.status = format!("已定位远程文件   行 {}", row + 1);
        } else {
            self.status = "当前文本与搜索结果不符，已保留光标位置".into();
        }
    }
}
