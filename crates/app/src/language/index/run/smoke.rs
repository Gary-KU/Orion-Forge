//! Local --smoke-bridge only. Exercise GPUI consent and navigation against
//! the real bound SFTP fixture without opening a network or launching an agent.
use super::*;

impl Workspace {
    pub(crate) fn smoke_index_settings(&mut self, cx: &mut Context<Self>) {
        assert_eq!(self.desk().unwrap().host, "fixture");
        let Content::Code(e) = &mut self.tabs[self.active].content else {
            panic!()
        };
        e.doc.set_cursor(0, 4);
        self.open_appearance(cx);
        self.style_choice(appearance::Choice::Page(5), cx);
        self.style_choice(appearance::Choice::Index(Op::Probe), cx);
        assert!(
            matches!(self.prompt.as_ref().map(|p| &p.mode), Some(Mode::Index(_))),
            "{}",
            self.status
        );
        self.prompt_key("escape", cx);
        assert!(self.appearance_open() && self.operation.is_none());
        self.style_choice(appearance::Choice::Index(Op::Path(Tool::Ctags)), cx);
        self.insert("/opt/bin/ctags");
        self.submit(cx);
        assert_eq!(self.desk().unwrap().index.paths.ctags, "/opt/bin/ctags");
        self.style_choice(appearance::Choice::Index(Op::Build), cx);
        let prompt = self.prompt.as_mut().unwrap();
        assert!(prompt.editable());
        prompt.value = "../".into();
        self.submit(cx);
        assert!(
            self.appearance_open()
                && self.desk().unwrap().index.busy.is_none()
                && self.appearance.error.contains("子目录")
        );
    }
    pub(crate) fn smoke_index_hits(&mut self, cx: &mut Context<Self>) {
        let Some(Prompt {
            mode: Mode::Index(req),
            ..
        }) = self.prompt.take()
        else {
            panic!("{}", self.status)
        };
        assert_eq!(req.file, "msm/msm_drv.c");
        assert_eq!(req.symbol, "isolated");
        assert_eq!(req.binding.root.host(), "fixture");
        let items = [2, 1]
            .map(|line| forge_remote_agent::tags::Symbol {
                path: req.file.clone(),
                line,
                name: req.symbol.clone(),
                signature: "(void)".into(),
            })
            .to_vec();
        self.finish_index(
            req.binding,
            Ok(Output::Hits(Matches {
                source: Provider::Ctags,
                note: String::new(),
                items,
            })),
            true,
            false,
            cx,
        );
        assert_eq!(self.picker.as_ref().unwrap().len(), 2);
        assert!(self.indicators().unwrap().contains("ctags"));
    }
}
