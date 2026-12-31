use super::*;

impl Workspace {
    pub(super) fn context_menu_rows(&self, kind: &Menu) -> Vec<Item> {
        use Item as I;
        match kind {
            Menu::Device(d, false) => vec![
                I::new("编辑参数", "pencil", Op::EditDevice(d.clone()))
                    .when(self.can_edit_device()),
                I::new("刷新设备配置", "clock", Op::RefreshDevices).when(self.can_edit_device()),
                I::new("删除配置…", "trash", Op::ConfirmDeviceRemoval(d.clone()))
                    .when(self.can_edit_device())
                    .line()
                    .destructive(),
            ],
            Menu::Device(d, true) => vec![
                I::new("取消", "arrow", Op::Cancel),
                I::new("确认删除配置", "trash", Op::RemoveDevice(d.clone()))
                    .when(self.can_edit_device())
                    .destructive(),
            ],
            Menu::RemoteFolder {
                host, path, name, ..
            } => {
                let mut rows = vec![
                    I::new(
                        "以此目录作为根目录",
                        "folder",
                        Op::SetRemoteRoot {
                            host: host.clone(),
                            path: path.clone(),
                        },
                    ),
                    I::new(
                        "新建文件",
                        "file-plus",
                        Op::NewRemoteEntry {
                            dir: path.clone(),
                            is_dir: false,
                        },
                    )
                    .line(),
                    I::new(
                        "新建文件夹",
                        "folder-plus",
                        Op::NewRemoteEntry {
                            dir: path.clone(),
                            is_dir: true,
                        },
                    ),
                    I::new("复制路径", "copy", Op::CopyPath(path.clone())).line(),
                ];
                if let Some(rel) = self.remote_copy_relative(host, path) {
                    rows.push(I::new("复制相对路径", "copy", Op::CopyRelPath(rel)));
                }
                rows.push(I::new("复制文件名", "copy", Op::CopyName(name.clone())));
                rows
            }
            Menu::RemoteFile {
                host,
                path,
                parent,
                name,
            } => {
                let mut rows = vec![I::new("复制路径", "copy", Op::CopyPath(path.clone()))];
                if let Some(rel) = self.remote_copy_relative(host, path) {
                    rows.push(I::new("复制相对路径", "copy", Op::CopyRelPath(rel)));
                }
                rows.push(I::new("复制文件名", "copy", Op::CopyName(name.clone())));
                rows.push(
                    I::new(
                        "在此目录新建文件",
                        "file-plus",
                        Op::NewRemoteEntry {
                            dir: parent.clone(),
                            is_dir: false,
                        },
                    )
                    .line(),
                );
                rows.push(I::new(
                    "在此目录新建文件夹",
                    "folder-plus",
                    Op::NewRemoteEntry {
                        dir: parent.clone(),
                        is_dir: true,
                    },
                ));
                rows
            }
            Menu::LocalFolder { relative, name } => {
                let rel = relative.to_string_lossy().replace('\\', "/");
                vec![
                    I::new(
                        "以此目录作为根目录",
                        "folder",
                        Op::SetLocalRoot(relative.clone()),
                    ),
                    I::new(
                        "新建文件",
                        "file-plus",
                        Op::NewLocalEntry {
                            dir: relative.clone(),
                            is_dir: false,
                        },
                    )
                    .line(),
                    I::new(
                        "新建文件夹",
                        "folder-plus",
                        Op::NewLocalEntry {
                            dir: relative.clone(),
                            is_dir: true,
                        },
                    ),
                    I::new(
                        "复制路径",
                        "copy",
                        Op::CopyPath(self.cwd.join(relative).to_string_lossy().into_owned()),
                    )
                    .line(),
                    I::new("复制相对路径", "copy", Op::CopyRelPath(rel)),
                    I::new("复制文件名", "copy", Op::CopyName(name.clone())),
                ]
            }
            Menu::LocalFile {
                relative,
                parent,
                name,
            } => {
                let rel = relative.to_string_lossy().replace('\\', "/");
                vec![
                    I::new(
                        "复制路径",
                        "copy",
                        Op::CopyPath(self.cwd.join(relative).to_string_lossy().into_owned()),
                    ),
                    I::new("复制相对路径", "copy", Op::CopyRelPath(rel)),
                    I::new("复制文件名", "copy", Op::CopyName(name.clone())),
                    I::new(
                        "在此目录新建文件",
                        "file-plus",
                        Op::NewLocalEntry {
                            dir: parent.clone(),
                            is_dir: false,
                        },
                    )
                    .line(),
                    I::new(
                        "在此目录新建文件夹",
                        "folder-plus",
                        Op::NewLocalEntry {
                            dir: parent.clone(),
                            is_dir: true,
                        },
                    ),
                ]
            }
            Menu::GitFile {
                repo,
                sha,
                path,
                name,
                deleted,
            } => {
                let mut rows = vec![
                    I::new(
                        "打开差异",
                        "code",
                        Op::Git(repo.clone(), git::Op::Patch(sha.clone(), path.clone())),
                    )
                    .key("Enter"),
                    I::new(
                        "打开文件",
                        "file",
                        Op::OpenGitFile(repo.clone(), path.clone()),
                    )
                    .when(!*deleted && repo.file_location(path).is_some()),
                ];
                if let Some(abs) = repo.file_abs_path(path) {
                    rows.push(I::new("复制路径", "copy", Op::CopyPath(abs)).line());
                    rows.push(I::new("复制相对路径", "copy", Op::CopyRelPath(path.clone())));
                } else {
                    rows.push(
                        I::new("复制相对路径", "copy", Op::CopyRelPath(path.clone())).line(),
                    );
                }
                rows.push(I::new("复制文件名", "copy", Op::CopyName(name.clone())));
                rows.push(
                    I::new(
                        "按此文件筛选提交",
                        "search",
                        Op::Git(repo.clone(), git::Op::Path(Some(path.clone()))),
                    )
                    .key("X")
                    .line(),
                );
                rows
            }
            Menu::Tab(index) => {
                let Some(tab) = self.tabs.get(*index) else {
                    return Vec::new();
                };
                let mut rows = Vec::new();
                let copy_info = match &tab.content {
                    Content::Code(ed) => match &ed.origin {
                        Origin::Remote { file, .. } | Origin::Log { file, .. } => {
                            let rel = self.remote_copy_relative(&file.host, &file.path);
                            let name = file
                                .path
                                .rsplit('/')
                                .next()
                                .unwrap_or(&file.path)
                                .to_owned();
                            Some((file.path.clone(), rel, name))
                        }
                        Origin::Local(path) => {
                            let abs = path.to_string_lossy().into_owned();
                            let rel = crate::project::local_rel_path(&self.cwd, path)
                                .map(|r| r.to_string_lossy().replace('\\', "/"));
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| abs.clone());
                            Some((abs, rel, name))
                        }
                    },
                    _ => None,
                };
                if copy_info.is_some() {
                    rows.push(I::new("在文件栏中定位", "folder", Op::RevealTab(*index)));
                }
                if let Some((path, rel, name)) = copy_info {
                    rows.push(I::new("复制路径", "copy", Op::CopyPath(path)));
                    if let Some(rel) = rel {
                        rows.push(I::new("复制相对路径", "copy", Op::CopyRelPath(rel)));
                    }
                    rows.push(I::new("复制文件名", "copy", Op::CopyName(name)));
                }
                if let Content::Shell(sh) = &tab.content {
                    if let Some(cfg) = sh.term.serial_config() {
                        rows.push(
                            I::new("切换波特率…", "sliders", Op::SerialBaudMenu(*index))
                                .key(cfg.baud.to_string()),
                        );
                    }
                    let (can_disconnect, can_reconnect) = session_menu_state(sh);
                    if can_disconnect {
                        rows.push(I::new(
                            "断开会话",
                            "session-disconnect",
                            Op::DisconnectTab(*index),
                        ));
                    } else if can_reconnect {
                        rows.push(I::new(
                            "重新连接会话",
                            "session-reconnect",
                            Op::ReconnectTab(*index),
                        ));
                    }
                }
                rows.push(I::new("关闭标签", "close", Op::CloseTab(*index)).line());
                rows
            }
            Menu::SerialBaud(index) => {
                let Some(cfg) = self.tabs.get(*index).and_then(|tab| match &tab.content {
                    Content::Shell(sh) => sh.term.serial_config(),
                    _ => None,
                }) else {
                    return Vec::new();
                };
                let mut rows: Vec<Item> = SERIAL_BAUDS
                    .iter()
                    .map(|&(baud, label)| {
                        let active = cfg.baud == baud;
                        I::new(
                            label,
                            if active { "check" } else { "plug" },
                            Op::SerialBaud(baud),
                        )
                        .key(if active { "当前" } else { "" })
                    })
                    .collect();
                let custom_active = !SERIAL_BAUDS.iter().any(|&(baud, _)| baud == cfg.baud);
                rows.push(
                    I::new(
                        "自定义波特率…",
                        if custom_active { "check" } else { "sliders" },
                        Op::SerialBaudCustom,
                    )
                    .key(if custom_active {
                        Cow::Owned(format!("当前 {}", cfg.baud))
                    } else {
                        Cow::Borrowed("")
                    })
                    .line(),
                );
                rows
            }
            Menu::Host(e) => {
                let auto = self.ft_hosts.enabled(&e.destination);
                let mut items = vec![
                    self.menu_action_item(
                        "连接终端",
                        "terminal",
                        Action::Host(e.label.clone(), e.destination.clone()),
                    ),
                    I::new(
                        if auto {
                            "关闭 ft 自动加载"
                        } else {
                            "记住 ft 并连接"
                        },
                        "code",
                        Op::HostFt(e.clone(), !auto),
                    )
                    .key("Bash"),
                    I::new("浏览远程文件", "folder", Op::Files(e.destination.clone())).key("SFTP"),
                    I::new(
                        "撤销项目授权",
                        "folder",
                        Op::ForgetProjects(e.destination.clone()),
                    ),
                    I::new("编辑主机", "pencil", Op::Edit(Some(e.clone()))).line(),
                ];
                if e.imported && e.modified {
                    items.push(I::new("还原导入值", "clock", Op::Reset(e.id.clone())));
                }
                let mut ids = self.hub.entries.iter().filter(|h| !h.hidden);
                let first = ids.clone().next().is_some_and(|x| x.id == e.id);
                let last = ids.next_back().is_some_and(|x| x.id == e.id);
                items.extend([
                    I::new("上移一位", "up", Op::Move(e.id.clone(), false)).when(!first),
                    I::new("下移一位", "down", Op::Move(e.id.clone(), true)).when(!last),
                    I::new(
                        if e.imported {
                            "从列表移除"
                        } else {
                            "删除主机"
                        },
                        "trash",
                        Op::Remove(e.clone()),
                    )
                    .line()
                    .destructive(),
                ]);
                items
            }
            Menu::Minimap | Menu::Surface(_) | Menu::Bar(_) => Vec::new(),
        }
    }
}
