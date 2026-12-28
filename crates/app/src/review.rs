//! A review pins both document snapshots. Automatic replacement additionally
//! pins the authorizing SSH desk across the local diff and the SFTP read.
use super::*;
use forge_editor::diff::{self, Diff};
use std::{rc::Weak, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
pub enum Choice {
    Cancel,
    Verify,
    Publish,
    Replace,
}

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Local,
    Verified,
    Conflict,
    Recheck,
    Blocked,
}

pub struct Review {
    pub file: RemoteFile,
    pub login: Option<String>,
    pub(super) project: Option<remote::browser::ProjectRoot>,
    eligible: bool,
    pub original: Arc<str>,
    // An unexportable document has no payload, even an empty one.
    pub edited: Option<Arc<str>>,
    pub revision: u64,
    pub diff: Diff,
    pub state: State,
}

struct Check {
    login: String,
    changed: bool,
    diff: Option<Diff>,
}

impl Review {
    pub(super) fn draft(
        file: RemoteFile,
        original: Arc<str>,
        edited: Option<Arc<str>>,
        revision: u64,
    ) -> Self {
        let (state, diff, eligible) = match &edited {
            Some(text) => (
                State::Local,
                diff::compare(&original, text),
                forge_remote_agent::save::eligible(&file.path, &original, text),
            ),
            None => (State::Blocked, Diff::default(), false),
        };
        Self {
            file,
            login: None,
            project: None,
            eligible,
            original,
            edited,
            revision,
            diff,
            state,
        }
    }

    fn current(&self, s: &Workspace) -> bool {
        if self.file.path.starts_with('/')
            && (self.project.is_none() || s.project_for(&self.file) != self.project)
        {
            return false;
        }
        matches!(s.tabs.get(s.active).map(|t| &t.content), Some(Content::Code(e))
            if e.doc.stamp().0 == self.revision && matches!(&e.origin,
                Origin::Remote{file, original, ..} if file == &self.file && Arc::ptr_eq(original,&self.original)))
    }
    fn replaceable(&self) -> bool {
        self.edited.is_some() && !self.diff.truncated && self.eligible
    }
    pub fn allowed(&self, replace: bool) -> bool {
        // An ordinary, unscoped SFTP path can never acquire project-write
        // permission by merely being absolute. Recheck even new revisions.
        if self.file.path.starts_with('/')
            && !self.project.as_ref().is_some_and(|root| {
                root.host() == self.file.host
                    && root.contains(&self.file.path)
                    && self.state == State::Verified
                    && self.login.as_deref() == Some(root.login())
            })
        {
            return false;
        }
        if replace {
            self.state == State::Verified && self.login.is_some() && self.replaceable()
        } else {
            self.edited.is_some() && matches!(self.state, State::Local | State::Verified)
        }
    }

    fn checked(&mut self, result: Result<Check, String>) -> String {
        self.login = None;
        match result {
            Ok(check) => {
                if let Some(diff) = check.diff {
                    self.diff = diff;
                }
                self.state = if check.changed {
                    State::Conflict
                } else {
                    self.login = Some(check.login);
                    State::Verified
                };
                String::new()
            }
            Err(error) => {
                if self.state == State::Verified {
                    self.state = State::Local;
                }
                error
            }
        }
    }

    // No reuse of a pre-write verification, including after a lost reply.
    #[cfg(test)]
    fn require_recheck(&mut self) {
        self.login = None;
        if matches!(self.state, State::Local | State::Verified) {
            self.state = State::Recheck;
        }
    }

    /// A verified SFTP read does not prove that an agent is installed or
    /// that it will accept this file. Keep those checks explicit in the UI.
    pub(super) fn replacement_hint(&self) -> &'static str {
        if self.state == State::Blocked {
            "无法导出完整草稿，已禁止远程写入。"
        } else if self.state == State::Recheck {
            "不会自动重试。请先检查远端状态，再按 Ctrl+R 重新核对原文。"
        } else if self.state == State::Conflict {
            "远端原文已变更。已停止发布新修订和原位保存。"
        } else if self.project.is_some() && self.state == State::Local {
            "挂载项目 · 按 Ctrl+R 核对原文和真实路径，再选择发布修订或原位保存。"
        } else if self.diff.truncated {
            "差异预览已精简，不能原位保存。新修订仍包含完整草稿。"
        } else if !self.eligible {
            "此路径或内容不支持原位保存。可发布新修订或另存本地副本。"
        } else if self.allowed(true) {
            "原位保存需 Linux 端的 forge-remote-agent。按 Ctrl+Enter 再输入 SAVE，代理将复核原文并保留备份。"
        } else {
            "原位保存需 Linux 端的 forge-remote-agent。请先按 Ctrl+R 核对原文。"
        }
    }
}

// A tab index, hostname or editor revision alone cannot identify a session.
// Keep the weak ID on the UI thread only, never in the I/O job.
struct Permit(Weak<()>);

impl Permit {
    fn capture(s: &Workspace) -> Option<Self> {
        let index = s.desk_index()?;
        s.fast_save_enabled(index)
            .then_some(Self(s.desk()?.owner()))
    }
    fn valid(&self, s: &Workspace) -> bool {
        Self::capture(s).is_some_and(|now| now.0.ptr_eq(&self.0))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent {
    Save,
    Inspect,
}

fn short_path_name(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let mut parts = trimmed
        .rsplit(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".");
    let Some(file) = parts.next() else {
        return path.to_owned();
    };
    if let Some(parent) = parts.next() {
        let two = format!("{parent}/{file}");
        if two.chars().count() <= 40 {
            return two;
        }
    }
    file.to_owned()
}

fn save_aborted_status(path: &str, reason: &str) -> String {
    let short_name = short_path_name(path);
    format!("保存未写入（草稿已保留）· {short_name} · {reason}")
}

pub(super) struct FastSave {
    pub(super) review: Box<Review>,
}

impl FastSave {
    pub(super) fn failed(self, s: &mut Workspace, error: &str) {
        // A subsequent explicit save always captures a fresh owner and rechecks the base.
        s.status = save_aborted_status(&self.review.file.path, error);
    }
}

impl Workspace {
    pub(super) fn start_review(&mut self, intent: Intent, cx: &mut Context<Self>) {
        let Some(Content::Code(e)) = self.tabs.get(self.active).map(|t| &t.content) else {
            return;
        };
        let Origin::Remote { file, original, .. } = &e.origin else {
            return;
        };
        let revision = e.doc.stamp().0;
        let project = self
            .project_for(file)
            .filter(|_| file.path.starts_with('/'));
        if file.path.starts_with('/') && project.is_none() {
            self.status = save_aborted_status(&file.path, "项目授权已失效，请在原终端重新打开项目");
            return;
        }
        let permit = match intent {
            Intent::Inspect => None,
            Intent::Save => {
                let Some(permit) = Permit::capture(self) else {
                    self.status =
                        save_aborted_status(&file.path, "需原 SSH 会话并开启快速原位保存");
                    return;
                };
                Some(permit)
            }
        };
        let busy = self.jobs.transfers.pending() != 0;
        let edited: Arc<str> = match e.doc.export_text() {
            Err(error) => {
                if intent == Intent::Save {
                    self.status = save_aborted_status(&file.path, &error);
                } else {
                    let review = Review::draft(file.clone(), original.clone(), None, revision);
                    self.present_review(Box::new(review), error);
                }
                return;
            }
            Ok(text) if text == original.as_ref() => {
                self.status = "草稿与基准版本一致，无需写入远端".into();
                return;
            }
            Ok(text) => text.into(),
        };
        let file = file.clone();
        let original = original.clone();
        let ticket = self.ticket("正在比较本地草稿…    Esc 取消");
        cx.spawn(async move |this, cx| {
            let review = cx
                .background_executor()
                .spawn(async move {
                    let mut review = Review::draft(file, original, Some(edited), revision);
                    if let Some(root) = project {
                        review.eligible = forge_remote_agent::save::eligible_project(
                            root.physical(),
                            &review.file.path,
                            &review.original,
                            review.edited.as_deref().unwrap_or_default(),
                        );
                        review.project = Some(root);
                    }
                    Box::new(review)
                })
                .await;
            if ticket.upgrade().is_none() {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.jobs.operation = None;
                match permit {
                    None => s.present_review(review, String::new()),
                    Some(permit)
                        if review.current(s)
                            && review.replaceable()
                            && permit.valid(s)
                            && !busy
                            && s.jobs.transfers.pending() == 0 =>
                    {
                        s.verify_review(review, Some(permit), cx);
                    }
                    Some(_) => {
                        let reason = if !review.replaceable() {
                            review.replacement_hint()
                        } else {
                            "SSH 会话已变化或有其他传输正在进行。"
                        };
                        s.status = save_aborted_status(&review.file.path, reason);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn verify_review(
        &mut self,
        review: Box<Review>,
        permit: Option<Permit>,
        cx: &mut Context<Self>,
    ) {
        let Some(edited) = review.edited.clone() else {
            return;
        };
        let file = review.file.clone();
        let original = review.original.clone();
        let conflict = review.state == State::Conflict;
        let project = review.project.clone();
        self.file_request_with_context(
            files::Request::Read,
            "正在通过 SFTP 核对远端原文…   Esc 取消",
            move |session| {
                let (login, latest) = match project {
                    Some(root) if root.host() == file.host => (
                        root.login().to_owned(),
                        session.project_read(&root, &file.path)?,
                    ),
                    Some(_) => return Err("项目主机已变化，未发送".into()),
                    None => session.read_for_review(&file.host, &file.path)?,
                };
                let changed = latest != original.as_ref();
                let diff = (changed || conflict).then(|| diff::compare(&latest, &edited));
                Ok(Check {
                    login,
                    changed,
                    diff,
                })
            },
            move |s, result, cx| {
                let mut review = review;
                let error = review.checked(result);
                let Some(permit) = permit else {
                    s.present_review(review, error);
                    return;
                };
                let ready = review.current(s) && permit.valid(s) && review.allowed(true);
                let attempt = FastSave { review };
                if ready {
                    s.publish_fast(attempt, cx);
                } else {
                    let reason = if !error.is_empty() {
                        error.as_str()
                    } else if attempt.review.state == State::Conflict {
                        "远端原文已变化"
                    } else {
                        "SSH 会话、授权或草稿已变化，未提交写入。"
                    };
                    attempt.failed(s, reason);
                }
            },
            cx,
        );
    }
    fn present_review(&mut self, review: Box<Review>, error: String) {
        if review.current(self) {
            self.status.clear();
            self.prompt = Some(Prompt {
                mode: Mode::Publish(review),
                value: error,
            });
        } else {
            self.status = "文档已变化，请重新比较".into();
        }
    }
    pub(super) fn review_action(&mut self, op: Choice, cx: &mut Context<Self>) {
        if !matches!(
            self.prompt.as_ref().map(|p| &p.mode),
            Some(Mode::Publish(_))
        ) {
            return;
        }
        let Some(Prompt {
            mode: Mode::Publish(review),
            value,
        }) = self.prompt.take()
        else {
            return;
        };
        if op == Choice::Cancel {
            self.status.clear();
            return;
        }
        if !review.current(self) {
            self.status = "文档已变化，请重新比较".into();
            return;
        }
        match op {
            Choice::Verify if review.state != State::Blocked => {
                self.verify_review(review, None, cx)
            }
            Choice::Replace if review.allowed(true) => {
                self.prompt = Some(Prompt {
                    mode: Mode::Replace(review),
                    value: String::new(),
                });
            }
            Choice::Publish if review.allowed(false) => self.accept_review(*review, false, cx),
            _ => self.present_review(review, value),
        }
    }
    pub(super) fn accept_review(&mut self, review: Review, replace: bool, cx: &mut Context<Self>) {
        if !review.current(self) || !review.allowed(replace) || self.is_publishing() {
            self.status = "文档或核对状态已变化，未写入".into();
            return;
        }
        self.publish_review(review, replace, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn review_distinguishes_new_revision_from_verified_replacement() {
        let mut review = Review {
            project: None,
            file: RemoteFile {
                host: "fixture".into(),
                path: "./project/main.c".into(),
            },
            login: None,
            eligible: true,
            original: "a".into(),
            edited: Some("b".into()),
            revision: 1,
            diff: diff::compare("a", "b"),
            state: State::Local,
        };
        assert!(review.allowed(false) && !review.allowed(true));
        assert!(review.replacement_hint().contains("Ctrl+R"));
        review.state = State::Verified;
        assert!(!review.allowed(true));
        review.login = Some("/home/fixture".into());
        assert!(review.allowed(false) && review.allowed(true));
        let hint = review.replacement_hint();
        for text in ["forge-remote-agent", "SAVE", "备份"] {
            assert!(hint.contains(text));
        }
        review.eligible = false;
        assert!(review.allowed(false) && !review.allowed(true));
        assert!(review.replacement_hint().contains("不支持"));
        review.eligible = true;
        review.diff.truncated = true;
        assert!(review.allowed(false) && !review.allowed(true));
        assert!(review.replacement_hint().contains("精简"));
        review.state = State::Conflict;
        assert!(!review.allowed(false) && !review.allowed(true));
        assert!(review.replacement_hint().contains("停止"));
    }

    fn ready() -> Review {
        let mut review = Review::draft(
            RemoteFile {
                host: "fixture".into(),
                path: "./project/main.c".into(),
            },
            "original\n".into(),
            Some("new\n".into()),
            3,
        );
        assert!(review.replaceable());
        assert!(!review.allowed(true));
        assert!(
            review
                .checked(Ok(Check {
                    login: "/home/fixture".into(),
                    changed: false,
                    diff: None,
                }))
                .is_empty()
        );
        review
    }

    #[test]
    fn only_unchanged_verified_snapshots_can_replace() {
        let mut review = ready();
        assert!(review.allowed(true));
        assert_eq!(review.login.as_deref(), Some("/home/fixture"));
        let latest = diff::compare("external\n", "new\n");
        review.checked(Ok(Check {
            login: "/other".into(),
            changed: true,
            diff: Some(latest),
        }));
        assert!(review.state == State::Conflict);
        assert!(!review.allowed(false) && !review.allowed(true));
        assert!(review.login.is_none());
        assert!(
            review
                .diff
                .rows
                .iter()
                .any(|row| row.text.contains("external"))
        );
        review.checked(Err("disconnected".into()));
        assert!(review.state == State::Conflict);
    }

    #[test]
    fn missing_reply_requires_an_explicit_fresh_check() {
        let mut review = ready();
        review.require_recheck();
        assert!(review.login.is_none());
        assert!(!review.allowed(false) && !review.allowed(true));
        assert!(review.replacement_hint().contains("不会自动重试"));
        assert_eq!(review.checked(Err("offline".into())), "offline");
        assert!(!review.allowed(false) && !review.allowed(true));
        review.checked(Ok(Check {
            login: "/home/fixture".into(),
            changed: false,
            diff: None,
        }));
        assert!(review.allowed(true));
    }

    #[test]
    fn too_large_or_unexportable_drafts_have_no_publishable_payload() {
        let mut doc = Document::from_remote("a").unwrap();
        doc.insert(&"x".repeat(1024 * 1024));
        let export = doc.export_text();
        assert!(export.is_err());
        let review = Review::draft(ready().file, "a".into(), export.ok().map(Arc::from), 3);
        assert!(review.state == State::Blocked);
        assert!(review.diff.rows.is_empty() && review.edited.is_none());
        assert!(!review.allowed(false) && !review.allowed(true));
        assert!(doc.dirty());
    }

    #[test]
    fn ineligible_paths_and_clipped_diffs_never_enter_fast_save() {
        let mut file = ready().file;
        let review = Review::draft(file.clone(), "a".into(), Some("x".repeat(1024).into()), 1);
        assert!(review.diff.truncated && !review.replaceable());
        file.path = "./project/.env".into();
        let review = Review::draft(file, "a".into(), Some("b".into()), 1);
        assert!(!review.replaceable());
    }

    #[test]
    fn short_path_name_keeps_tail_segments_and_falls_back_to_basename() {
        assert_eq!(short_path_name("main.c"), "main.c");
        assert_eq!(short_path_name("./project/main.c"), "project/main.c");
        assert_eq!(
            short_path_name("/home/dev/alps/kernel-5.10/drivers/gpu/drm/msm_drv.c"),
            "drm/msm_drv.c"
        );
        assert_eq!(
            short_path_name(
                "/a/very_long_directory_segment_name_here/very_long_source_filename_here.c"
            ),
            "very_long_source_filename_here.c"
        );
        let msg = save_aborted_status(
            "/home/dev/alps/kernel-5.10/drivers/gpu/drm/msm_drv.c",
            "远端原文已变化",
        );
        assert_eq!(
            msg,
            "保存未写入（草稿已保留）· drm/msm_drv.c · 远端原文已变化"
        );
    }
}
