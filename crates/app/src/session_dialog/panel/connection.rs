//! Connection-specific controls and read-only transport details.
use super::*;
use crate::hosts::HostEntry;

// Only the existing host book supplies choices. Filtering never parses the
// query as an endpoint or initiates an OpenSSH process.
fn matching_hosts(entries: &[HostEntry], query: &str) -> Vec<usize> {
    let query = query.trim().as_bytes();
    let contains = |text: &str| {
        text.as_bytes()
            .windows(query.len())
            .any(|part| part.eq_ignore_ascii_case(query))
    };
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            !e.hidden && (query.is_empty() || contains(&e.label) || contains(&e.destination))
        })
        .map(|(i, _)| i)
        .collect()
}

impl Sheet<'_> {
    pub(super) fn group_picker(&self, cx: &Context<Workspace>) -> Div {
        self.picker_rows(
            "ssh-groups",
            List::Groups,
            self.ws.saved.groups().len() + 1,
            cx,
            |ui, i, cx| {
                let group = if i == 0 {
                    ""
                } else {
                    ui.ws.saved.groups().get(i - 1)?.as_str()
                };
                let chosen = ui.current.trim() == group;
                let p = ui.p;
                let row = strip()
                    .w_full()
                    .h(px(PICKER_ROW))
                    .px(px(6.))
                    .rounded(px(forge_ui::R_XS))
                    .when(chosen, |d| d.bg(rgba(p.soft)))
                    .child(icon(
                        if chosen { "check" } else { "folder" },
                        crate::icons::IconSize::Small,
                        if chosen { p.accent } else { p.secondary },
                    ))
                    .child(div().min_w_0().truncate().child(if group.is_empty() {
                        "未分组".to_owned()
                    } else {
                        group.to_owned()
                    }));
                Some(ui.action_with_radius(
                    row,
                    ("ssh-group", i),
                    Intent::Group(group.to_owned()),
                    Some(forge_ui::R_XS),
                    cx,
                ))
            },
        )
    }

    fn host_row(&self, host: &HostEntry, cx: &Context<Workspace>) -> Stateful<Div> {
        let p = self.p;
        let current = self.f.display(Field::Address, self.current);
        let active = [
            current.trim(),
            self.f.display(Field::User, self.current).trim(),
            self.f.display(Field::SshPort, self.current).trim(),
        ] == Form::destination_fields(&host.destination);
        let row = strip()
            .w_full()
            .h(px(PICKER_ROW))
            .px(px(6.))
            .rounded(px(forge_ui::R_XS))
            .when(active, |d| d.bg(rgba(p.soft)))
            .child(icon(
                if active { "check" } else { "server" },
                crate::icons::IconSize::Small,
                if active { p.accent } else { p.secondary },
            ))
            .child(div().min_w_0().truncate().child(host.label.clone()))
            .child(div().flex_1())
            .when(host.label != host.destination, |d| {
                d.child(caption(host.destination.clone(), p).min_w_0().truncate())
            });
        self.action_with_radius(
            row,
            SharedString::from(format!("ssh-{}", host.id)),
            Intent::Alias(host.destination.clone()),
            Some(forge_ui::R_XS),
            cx,
        )
    }

    pub(super) fn term_selector(&self, cx: &Context<Workspace>) -> Div {
        let mut row = strip()
            .flex_wrap()
            .child(caption("终端", self.p).w(px(40.)));
        for name in ["xterm-256color", "xterm", "vt100"] {
            row = row.child(self.choice(
                name,
                name,
                name == self.f.terminal(),
                Intent::Terminal(name),
                cx,
            ));
        }
        row
    }

    pub(super) fn timeout_selector(&self, seconds: u8, cx: &Context<Workspace>) -> Div {
        self.options(
            "超时",
            "connect-timeout",
            &[(5, "5s"), (10, "10s"), (30, "30s"), (60, "60s")]
                .map(|(n, label)| (label, seconds == n, Intent::Timeout(n))),
            cx,
        )
    }
    pub(super) fn data_mode(&self) -> Div {
        let p = self.p;
        let mode = match self.f.kind {
            Kind::Ssh => "SSH 加密通道",
            Kind::Shell => "本地伪终端",
            Kind::Serial => "文本接收 · 文本或 HEX 发送",
            Kind::Telnet => "Telnet 明文",
        };
        let mut details = strip()
            .flex_wrap()
            .gap_x(px(12.))
            .gap_y(px(2.))
            .child(caption(format!("数据  {mode}"), p))
            .child(caption("字符集  UTF-8", p));
        if self.f.kind == Kind::Ssh {
            details = details.child(caption("系统  OpenSSH", p));
        }
        details
    }

    pub(super) fn ssh(&self, cx: &Context<Workspace>) -> Div {
        let p = self.p;
        let address = self.f.display(Field::Address, self.current);
        let matches = matching_hosts(&self.ws.hub.entries, address);
        let mut body = stack().gap(px(6.)).child(strip().child(self.field(
            Field::Address,
            "主机或 SSH 别名",
            "别名或 user@host:port",
            cx,
        )));
        if !matches.is_empty() {
            body = body
                .child(caption(
                    format!("{} 台主机 · 点选填入连接信息", matches.len()),
                    p,
                ))
                .child(self.picker_rows(
                    "ssh-hosts",
                    List::Hosts,
                    matches.len(),
                    cx,
                    move |ui, i, cx| {
                        let host = ui.ws.hub.entries.get(*matches.get(i)?)?;
                        (!host.hidden).then(|| ui.host_row(host, cx))
                    },
                ));
        } else if !address.is_empty() && self.ws.hub.entries.iter().any(|host| !host.hidden) {
            body = body.child(caption("无匹配主机，可输入地址", p));
        }
        let settings = &self.f.ssh;
        let timeout = self.timeout_selector(settings.timeout, cx);
        let keepalive = self.options(
            "保活",
            "ssh-keepalive",
            &[(0, "关闭"), (15, "15s"), (30, "30s"), (60, "60s")]
                .map(|(n, label)| (label, settings.keepalive == n, Intent::Keepalive(n))),
            cx,
        );
        body.child(
            strip()
                .child(self.field(Field::User, "登录用户", "跟随 OpenSSH", cx))
                .child(
                    self.field(Field::SshPort, "端口", "跟随 OpenSSH", cx)
                        .max_w(px(136.)),
                ),
        )
        .child(self.pair(timeout, keepalive))
        .child(self.term_selector(cx))
        .child(caption("密钥和凭据由 OpenSSH 管理", p))
    }

    pub(super) fn shell(&self, cx: &Context<Workspace>) -> Div {
        let p = self.p;
        let mut choices = strip().flex_wrap().child(caption("系统", p).w(px(40.)));
        for (id, name) in startup::available_shells()
            .into_iter()
            .filter(|(id, _)| *id > 0)
        {
            choices = choices.child(self.choice(
                ("session-shell", id as usize),
                name,
                self.f.shell == id,
                Intent::Shell(id),
                cx,
            ));
        }
        let browse = strip()
            .flex_none()
            .px(px(10.))
            .h(px(30.))
            .rounded(px(R_SM))
            .border_1()
            .border_color(rgba(p.hairline))
            .bg(rgb(p.surface))
            .text_size(px(12.))
            .child(icon("folder", crate::icons::IconSize::Small, p.secondary))
            .when(!self.small, |d| d.child("浏览"));
        let workspace = self.f.display(Field::Directory, self.current).is_empty();
        stack()
            .child(choices)
            .child(self.term_selector(cx))
            .child(
                strip()
                    .items_end()
                    .child(self.field(Field::Directory, "启动目录", "默认当前工作区", cx))
                    .child(self.action(browse, "choose-directory", Intent::ChooseDirectory, cx)),
            )
            .when(workspace, |d| {
                d.child(
                    caption(self.ws.cwd.display().to_string(), p)
                        .min_w_0()
                        .truncate(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::matching_hosts;
    use crate::hosts::HostEntry;
    #[test]
    fn alias_picker_matches_label_or_destination_without_unhiding_entries() {
        let entries = [
            ("生产环境", "dev@builder:2201", false),
            ("build", "test@private", true),
            ("build-RK", "build-host", false),
        ]
        .map(|(label, destination, hidden)| HostEntry {
            id: label.into(),
            label: label.into(),
            destination: destination.into(),
            imported: false,
            hidden,
            modified: false,
        });
        assert_eq!(matching_hosts(&entries, "  "), [0, 2]);
        assert_eq!(matching_hosts(&entries, " BuILD "), [0, 2]);
        assert_eq!(matching_hosts(&entries, "环境"), [0]);
        assert_eq!(matching_hosts(&entries, ":2201"), [0]);
        assert!(matching_hosts(&entries, "private").is_empty());
    }
}
