//! Local --smoke-bridge only. Exercise GPUI consent and navigation against
//! the real bound SFTP fixture without opening a network or launching an agent.
use super::*;

impl Workspace {
    pub(crate) fn smoke_index_settings(&mut self, cx: &mut Context<Self>) {
        assert_eq!(self.desk().unwrap().host, "fixture");
        let Content::Code(e) = &mut self.tabs[self.active].content else {
            panic!()
        };
        e.doc.select_word(1, 5);
        assert_eq!(query_position(e), (1, 4));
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
        assert!(self.appearance_open() && self.jobs.operation.is_none());
        self.style_choice(appearance::Choice::Index(Op::Path(Tool::Ctags)), cx);
        self.insert("/opt/bin/ctags");
        self.submit(cx);
        assert_eq!(self.desk().unwrap().index.paths.ctags, "/opt/bin/ctags");
        let i = self.desk_index().unwrap();
        let desk = self.tabs[i].desk_mut().unwrap();
        let physical = desk.bound_project().unwrap().physical().to_owned();
        let candidate = "prebuilts/clang/host/linux-x86/clang-r42/bin/clangd";
        let report = Report {
            arch: "x86_64".into(),
            tools: Tool::ALL.map(|_| forge_remote::toolchain::Status {
                found: Err("fixture".into()),
                managed: vec![],
            }),
            hints: serde_json::from_value(serde_json::json!({
                "clangd":[candidate],"java":[],"compile_commands":false
            }))
            .unwrap(),
        };
        assert!(report.valid());
        desk.index.catalog = Some(Catalog {
            report: Box::new(report),
            bundles: vec![],
        });
        assert_eq!(self.semantic_unavailable(), Some("缺 clangd"));
        self.style_choice(appearance::Choice::Index(Op::Suggest(Tool::Clangd, 0)), cx);
        assert_eq!(
            self.prompt.as_ref().unwrap().value,
            format!("{physical}/{candidate}")
        );
        self.prompt_key("escape", cx);
        assert!(
            self.desk().unwrap().index.paths.clangd.is_empty() && self.jobs.operation.is_none()
        );
        let owner = self.desk().unwrap().owner();
        assert!(!self.desk().unwrap().index.authorized(&owner));
        self.style_choice(appearance::Choice::Index(Op::Authorize), cx);
        self.submit(cx);
        assert!(self.desk().unwrap().index.authorized(&owner));
        for op in [Op::Definition, Op::Outline, Op::Fuzzy] {
            let Prompt {
                mode: Mode::Index(req),
                value,
            } = self.index_prompt(op).unwrap()
            else {
                panic!()
            };
            assert!(req.op.immediate(req.authorized, &value));
        }
        self.style_choice(appearance::Choice::Index(Op::Revoke), cx);
        assert!(!self.desk().unwrap().index.authorized(&owner));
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
        assert_eq!(req.binding.root.as_ref().unwrap().host(), "fixture");
        let i = self.desk_index().unwrap();
        self.tabs[i].desk_mut().unwrap().index.grant = Some(req.binding.owner.clone());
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
                fallback: None,
                source: Provider::Ctags,
                note: String::new(),
                items,
            })),
            true,
            false,
            cx,
        );
        assert_eq!(self.picker.as_ref().unwrap().len(), 2);
        assert!(self.indicators(false).unwrap().contains("ctags"));
    }
}
