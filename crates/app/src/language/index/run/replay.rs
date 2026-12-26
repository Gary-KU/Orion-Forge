//! --smoke-bridge: real menu dispatch with a fixed recording of Linux agent
//! replies (clangd C/C++ and Eclipse JDT LS). No external commands or file
//! chooser, no environment-provided results, no writes and no SSH request.
use super::*;
use std::collections::BTreeMap;

#[derive(serde::Deserialize)]
struct Recording {
    doc: rpc::Document,
    results: BTreeMap<String, Result<ResultSet, String>>,
}

impl Workspace {
    pub(crate) fn smoke_recorded_navigation(&mut self, cx: &mut Context<Self>) {
        let samples: BTreeMap<String, Recording> =
            serde_json::from_str(include_str!("recordings.json")).unwrap();
        let i = self.desk_index().unwrap();
        let desk = self.tabs[i].desk().unwrap();
        assert_eq!(desk.host, "fixture");
        let owner = desk.owner();
        let root = desk.bound_project().unwrap().path().to_owned();
        let nav = std::mem::take(&mut self.navigation);
        for (file, Recording { doc, results }) in samples {
            let active = self.active;
            let mut tab = Tab::from_remote(
                RemoteFile {
                    host: "fixture".into(),
                    path: format!("{root}/{file}"),
                },
                doc.text.clone(),
            )
            .unwrap();
            let Content::Code(e) = &mut tab.content else {
                panic!()
            };
            let Origin::Remote { owner: link, .. } = &mut e.origin else {
                panic!()
            };
            *link = owner.clone();
            std::mem::swap(&mut tab, &mut self.tabs[active]);
            for (name, reply) in results {
                let Content::Code(e) = &mut self.tabs[active].content else {
                    panic!()
                };
                e.doc.set_cursor(doc.row, doc.col);
                let menu = match name.as_str() {
                    "Definition" => "转到定义",
                    "Declaration" => "转到声明",
                    "References" => "查找引用",
                    "Preview" => "预览定义",
                    "Rename" => "重命名符号…",
                    _ => panic!(),
                };
                assert!(!self.desk().unwrap().index.authorized(&owner));
                self.smoke_symbol_menu(menu, cx);
                let Some(Prompt {
                    mode: Mode::Index(req),
                    ..
                }) = self.prompt.take()
                else {
                    panic!()
                };
                assert_eq!(req.file, file);
                let doc = rpc::Document {
                    text: doc.text.clone(),
                    row: doc.row,
                    col: doc.col,
                };
                let operation = match req.op {
                    Op::Definition => None,
                    Op::Declaration => Some(rpc::Navigation::Declaration),
                    Op::References => Some(rpc::Navigation::References),
                    Op::Preview => Some(rpc::Navigation::Preview),
                    Op::Rename => Some(rpc::Navigation::Rename(
                        if file.ends_with(".java") {
                            "compute"
                        } else {
                            "bumped"
                        }
                        .into(),
                    )),
                    _ => panic!(),
                };
                let jump = matches!(req.op, Op::Definition | Op::Declaration);
                let action = match operation {
                    None => Query::Definition {
                        file: file.clone(),
                        symbol: req.symbol,
                        doc: Some(doc),
                    },
                    Some(op) => {
                        assert_eq!(
                            op.label(),
                            match name.as_str() {
                                "Declaration" => "声明",
                                "Preview" => "定义预览",
                                "References" => "引用",
                                "Rename" => "重命名",
                                _ => panic!(),
                            }
                        );
                        Query::Navigate {
                            file: file.clone(),
                            doc,
                            operation: op,
                        }
                    }
                };
                if let Ok(set) = &reply {
                    assert!(rpc::valid_reply(&action, set));
                }
                let state = &mut self.tabs[i].desk_mut().unwrap().index;
                state.grant = Some(owner.clone());
                match reply {
                    Ok(ResultSet::Matches(hits)) => {
                        assert!(hits.items.iter().all(|s| s.path == file));
                        let row = hits.items[0].line as usize - 1;
                        let n = hits.items.len();
                        if !jump {
                            assert!(!hits.items[0].signature.is_empty());
                        }
                        self.finish_index(req.binding, Ok(Output::Hits(hits)), jump, false, cx);
                        if !jump || n > 1 {
                            assert_eq!(self.picker.as_ref().unwrap().len(), n);
                            self.pick(0, cx);
                        }
                        assert!(
                            matches!(&self.tabs[active].content,Content::Code(e) if e.doc.cursor().0==row)
                        );
                    }
                    Ok(ResultSet::Rename(plan)) => {
                        let changed = plan.new.clone();
                        self.finish_index(req.binding, Ok(Output::Rename(plan)), false, false, cx);
                        let preview = self.prompt.as_ref().unwrap();
                        assert!(preview.tool_confirmation() && preview.value.contains(&changed));
                        let Query::Navigate { doc, .. } = action else {
                            panic!()
                        };
                        assert!(
                            matches!(&self.tabs[active].content,Content::Code(e) if e.doc.completion_text().unwrap()==doc.text)
                        );
                        self.submit(cx);
                        let Content::Code(e) = &mut self.tabs[active].content else {
                            panic!()
                        };
                        assert!(e.doc.completion_text().unwrap().contains(&changed));
                        e.doc.undo();
                        assert_eq!(e.doc.completion_text().unwrap(), doc.text);
                    }
                    Err(reason) => {
                        self.finish_index(req.binding, Err(reason.clone().into()), jump, false, cx);
                        assert_eq!(self.status, reason);
                        eprintln!("recorded {file} {name} diagnostic: {reason}");
                    }
                    _ => panic!(),
                }
                eprintln!("recorded index menu {file} {name}: OK");
                assert_eq!(self.active, active);
                assert!(
                    self.prompt.is_none() && self.picker.is_none() && self.jobs.operation.is_none()
                );
                let state = &mut self.tabs[i].desk_mut().unwrap().index;
                state.revoke();
                state.source = None;
            }
            self.tabs[active] = tab;
        }
        self.navigation = nav;
        self.smoke_quick_module_index(cx);
        self.smoke_deferred_offers(cx);
    }

    fn smoke_quick_module_index(&mut self, cx: &mut Context<Self>) {
        let editor = self.active;
        let shell = self.desk_index().unwrap();
        let owner = self.tabs[shell].desk().unwrap().owner();
        let root = self.tabs[shell]
            .desk()
            .unwrap()
            .bound_project()
            .unwrap()
            .clone();
        let file = self.tabs[editor].remote_file().unwrap().path.clone();
        let path = physical_file(&root, &file).unwrap();
        let module = compdb::detect_module_dir(root.physical(), &path).unwrap();
        assert!(!module.is_empty());
        let symbol = self.current_symbol().expect("fixture cursor on a symbol");
        self.tabs[shell].desk_mut().unwrap().index.catalog = None;

        self.set_jump_hint(
            IndexError::new(
                ErrorCode::DatabaseMissing,
                "fixture missing compile_commands.json",
            ),
            Some(symbol.clone()),
            true,
        );
        assert_eq!(
            self.interaction.jump_hint.take().unwrap().ctags_module,
            Some(module.clone())
        );
        self.quick_ctags_module(module.clone());
        let Some(Prompt {
            mode: Mode::Index(req),
            value,
        }) = self.prompt.take()
        else {
            panic!("quick Ctags should offer build with an empty tool catalog");
        };
        assert!(matches!(req.op, Op::Build) && req.editable());
        assert_eq!(value, module);
        assert!(!self.tabs[shell].desk().unwrap().index.authorized(&owner));
        assert_eq!(req.binding.retry_definition.as_ref(), Some(&symbol));
        // Replay only a success reply. An ungranted lookup must still ask.
        self.finish_index(
            req.binding,
            Ok(Output::Indexed(value, "fixture indexed".into())),
            false,
            false,
            cx,
        );
        let Some(Prompt {
            mode: Mode::Index(req),
            ..
        }) = self.prompt.take()
        else {
            panic!("successful quick index should retry the original definition");
        };
        assert!(matches!(req.op, Op::Definition) && !req.authorized);
        assert_eq!(req.symbol, symbol);

        self.quick_ctags_module(module);
        let Some(Prompt {
            mode: Mode::Index(req),
            value,
        }) = self.prompt.take()
        else {
            panic!("second fixture build confirmation");
        };
        self.select(shell);
        self.finish_index(
            req.binding,
            Ok(Output::Indexed(value, "fixture indexed".into())),
            false,
            false,
            cx,
        );
        assert!(self.prompt.is_none() && self.jobs.operation.is_none());
        self.select(editor);
        eprintln!(
            "quick ctags: no_probe_required=true module_prefilled=true retry_requires_grant=true focus_change_safe=true"
        );
    }

    // Exercise the extracted kits without any server or install request. A
    // background probe must neither open a dialog over a different session nor
    // lose the first choice when the user probes again on the original tab.
    fn smoke_deferred_offers(&mut self, cx: &mut Context<Self>) {
        use crate::welcome::kits::{CLANG, JAVA};
        let missing = Box::new(Report {
            arch: "x86_64".into(),
            tools: Tool::ALL.map(|_| forge_remote::toolchain::Status {
                found: Err("fixture".into()),
                managed: vec![],
            }),
            hints: Default::default(),
        });
        let (catalog, _) = local_catalog(missing);
        if catalog.bundle(Tool::Clangd).is_none() || catalog.bundle(Tool::Jdtls).is_none() {
            return;
        }
        let request = |s: &Self| {
            let Mode::Index(req) = s.index_prompt(Op::Probe).unwrap().mode else {
                panic!()
            };
            req.binding
        };
        let active = self.active;
        let i = self.desk_index().unwrap();
        let key = request(self);
        assert_eq!(key.root.as_ref().unwrap().host(), "fixture");
        let index = &mut self.tabs[i].desk_mut().unwrap().index;
        index.project = key.root.clone();
        index.suggested_tools = CLANG | JAVA;
        self.select(0);
        assert!(!key.valid(self));
        self.finish_index(
            key,
            Ok(Output::Probed(None, Ok((catalog, String::new())))),
            false,
            false,
            cx,
        );
        assert!(self.prompt.is_none() && !self.jobs.tool_change);
        self.select(active);
        for (name, mask) in [("clangd", JAVA), ("jdtls", 0)] {
            let key = request(self);
            let catalog = self.tabs[i]
                .desk_mut()
                .unwrap()
                .index
                .catalog
                .take()
                .unwrap();
            self.finish_index(
                key,
                Ok(Output::Probed(None, Ok((catalog, String::new())))),
                false,
                false,
                cx,
            );
            let p = self.prompt.as_ref().unwrap();
            assert!(p.tool_confirmation() && p.value.contains(name));
            self.prompt_key("escape", cx);
            let desk = self.desk().unwrap();
            assert!(!self.jobs.tool_change && !desk.index.authorized(&desk.owner()));
            assert_eq!(desk.index.suggested_tools, mask);
        }
        self.tabs[i].desk_mut().unwrap().index.catalog = None;
        eprintln!(
            "deferred_kits=PASS background_prompt=false retry=clangd,jdtls cancel_no_grant=true"
        );
    }
}
