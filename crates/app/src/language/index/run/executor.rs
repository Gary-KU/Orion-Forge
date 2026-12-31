use super::*;

// This endpoint can identify a login without manufacturing a project root.
// Only a verified ProjectRoot ever reaches the source-query pipe.
pub(super) struct Endpoint {
    pub(super) host: String,
    pub(super) root: Option<ProjectRoot>,
    pub(super) agent: Option<bootstrap::Check>,
}

impl Endpoint {
    fn login(&self) -> Result<&str, String> {
        self.root
            .as_ref()
            .map(ProjectRoot::login)
            .or_else(|| {
                self.agent
                    .as_ref()
                    .filter(|a| a.for_host(&self.host) && a.installed.is_some())
                    .map(|a| a.home.as_str())
            })
            .ok_or_else(|| "请先检查配套代理".into())
    }

    fn probe(
        &self,
        client: &mut Client,
        paths: &Paths,
        cancel: impl Fn() -> bool,
    ) -> Result<Output, String> {
        let mut warning = String::new();
        let agent = if bootstrap::digest().is_some()
            && forge_remote::native_ssh::has_live_mux(&self.host)
        {
            let a = bootstrap::probe(&self.host)?;
            if self.root.as_ref().is_some_and(|r| r.login() != a.home) {
                return Err("SSH 账号与项目登录目录不符，请重新连接".into());
            }
            Some(a)
        } else {
            warning = "未启用配套代理部署，请使用含 Linux 代理的客户端及内置 SSH 连接。".into();
            None
        };
        if cancel() {
            return Err("已取消".into());
        }
        let paired = agent.as_ref().is_some_and(|a| a.installed.is_some());
        let result = if let Some(root) = &self.root {
            let action = if paired {
                Query::ProbeProject
            } else {
                Query::Probe
            };
            client
                .request(root, paths, action, cancel)
                .and_then(|reply| match reply {
                    ResultSet::Probe(report) => Ok(report),
                    _ => Err("工具探测响应不匹配".into()),
                })
        } else if let Some(a) = agent.as_ref().filter(|_| paired) {
            install::probe_account(&self.host, &a.home)
        } else if agent.is_some() {
            Err("未部署配套代理。请先确认部署，再检查账号工具。".into())
        } else {
            return Err(warning);
        };
        let tools = result.and_then(|report| {
            if paired && agent.as_ref().is_some_and(|a| a.arch != report.arch) {
                return Err("探测架构不一致，请重新连接 SSH".into());
            }
            let (catalog, detail) = local_catalog(report);
            warning.push_str(&detail);
            Ok((catalog, warning))
        });
        Ok(Output::Probed(agent, tools))
    }
}

pub(super) fn execute(
    client: Arc<Mutex<Client>>,
    endpoint: Endpoint,
    paths: Paths,
    work: Work,
    cancel: impl Fn() -> bool,
) -> Result<Output, IndexError> {
    let mut client = client
        .try_lock()
        .map_err(|_| "上次查询尚在退出，请稍后再试")?;
    if cancel() {
        return Err("索引已取消".into());
    }
    let query = match work {
        Work::Query(Query::Probe) => {
            return endpoint
                .probe(&mut client, &paths, cancel)
                .map_err(Into::into);
        }
        Work::InstallAgent => {
            client.reset();
            let check = endpoint
                .agent
                .as_ref()
                .filter(|c| c.for_host(&endpoint.host))
                .ok_or("请重新检查代理")?;
            check.install()?;
            return Ok(Output::Changed {
                note: "配套代理已部署，原代理不变。请重新检查",
                reprobe: true,
                agent_installed: true,
            });
        }
        Work::Deploy(b, progress) => {
            client.reset();
            install::deploy_account(&endpoint.host, endpoint.login()?, &b, |n| {
                progress.store(n, Ordering::Relaxed)
            })?;
            return Ok(Output::Changed {
                note: "部署与版本自检通过，请重新探测",
                reprobe: true,
                agent_installed: false,
            });
        }
        Work::Remove(t, v) => {
            client.reset();
            install::uninstall_account(&endpoint.host, endpoint.login()?, t.name(), &v)?;
            return Ok(Output::Changed {
                note: "已卸载托管版本，请重新探测",
                reprobe: true,
                agent_installed: false,
            });
        }
        Work::Definition(file, symbol, input, operation) => {
            let doc = input.map(|(input, row, col)| rpc::Document {
                text: input.into_text(),
                row,
                col,
            });
            if let Some(operation) = operation {
                Query::Navigate {
                    file,
                    doc: doc.ok_or("语义查询需要 1 MiB 以内的完整文档")?,
                    operation,
                }
            } else {
                Query::Definition { file, symbol, doc }
            }
        }
        Work::Query(q) => q,
    };
    let module = if let Query::Build(ref m) = query {
        m.clone()
    } else {
        String::new()
    };
    let root = endpoint.root.ok_or("未确认项目目录，不能查询代码")?;
    if bootstrap::digest().is_some()
        && forge_remote::native_ssh::has_live_mux(&endpoint.host)
        && bootstrap::ensure_installed(&endpoint.host).unwrap_or(false)
    {
        client.reset();
    }
    if cancel() {
        return Err("索引已取消".into());
    }
    let response = client.request_detailed(&root, &paths, query, cancel).map_err(|error| {
        if error.code == ErrorCode::AgentUnavailable
            && endpoint
                .agent
                .as_ref()
                .is_some_and(|a| a.for_host(&endpoint.host) && a.installed.is_none())
        {
            IndexError::new(ErrorCode::AgentNotInstalled,"当前账号尚未部署配套工具代理。请按 Ctrl+Shift+I 打开「远端开发工具」，点击「部署代理…」并完成确认后重新检查；不会替换原代理 ~/.local/bin/forge-remote-agent")
        } else {
            error
        }
    })?;
    match response {
        ResultSet::Built(summary) => Ok(Output::Indexed(module, summary)),
        ResultSet::Matches(hits) => Ok(Output::Hits(hits)),
        ResultSet::Rename(plan) => Ok(Output::Rename(plan)),
        ResultSet::Probe(_)
        | ResultSet::TextSearch(_)
        | ResultSet::Git(_)
        | ResultSet::GitLink(_)
        | ResultSet::GitAt { .. } => Err("索引服务返回了不匹配的响应".into()),
    }
}
