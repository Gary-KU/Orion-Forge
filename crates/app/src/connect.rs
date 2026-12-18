use super::*;

/// Accept one endpoint, never a shell command or configuration flags.
fn endpoint(raw: &str) -> Result<(String, u16), String> {
    let raw = raw.trim();
    let invalid = || "请输入主机、主机:端口或 [IPv6]:端口".to_owned();
    if raw.is_empty() || raw.contains(char::is_whitespace) {
        return Err(invalid());
    }
    if raw.parse::<std::net::Ipv6Addr>().is_ok() {
        return Ok((raw.into(), 23));
    }
    let (host, port) = if let Some(v) = raw.strip_prefix('[') {
        let (addr, rest) = v.split_once(']').ok_or_else(invalid)?;
        addr.parse::<std::net::Ipv6Addr>().map_err(|_| invalid())?;
        (
            addr,
            if rest.is_empty() {
                "23"
            } else {
                rest.strip_prefix(':').ok_or_else(invalid)?
            },
        )
    } else {
        let (addr, p) = raw.split_once(':').unwrap_or((raw, "23"));
        if addr.is_empty()
            || !addr
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            return Err(invalid());
        }
        (addr, p)
    };
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(invalid)?;
    Ok((host.to_owned(), port))
}
fn decode(raw: &str) -> Result<Vec<u8>, String> {
    let mut digits = raw.bytes().filter(|b| !b.is_ascii_whitespace());
    let mut out = Vec::new();
    let hex = |d: u8| (d as char).to_digit(16).ok_or("需要十六进制数字");
    while let Some(a) = digits.next() {
        let b = digits.next().ok_or("需要偶数个十六进制数字")?;
        out.push((hex(a)? * 16 + hex(b)?) as u8);
    }
    if out.is_empty() {
        return Err("尚未输入字节".into());
    }
    Ok(out)
}
impl Workspace {
    pub fn connect_telnet(&mut self, text: String, cx: &mut Context<Self>) {
        let (host, port) = match endpoint(&text) {
            Ok(pair) => pair,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let grid = self.grid;
        self.status = "正在连接 Telnet…".into();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Terminal::telnet(&host, port, grid.0, grid.1) })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.attach(format!("Telnet  {text}"), result, cx);
                cx.notify();
            });
        })
        .detach();
    }
    pub fn send_hex(&mut self, text: &str) {
        if let Some(Tab {
            content: Content::Shell(session),
            ..
        }) = self.tabs.get_mut(self.active)
        {
            self.status = match decode(text) {
                Ok(data) if session.term.send(&data) => format!("已入队 {} 字节", data.len()),
                Ok(_) => "终端忙或已退出，未发送".into(),
                Err(error) => error,
            };
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{decode, endpoint};
    #[test]
    fn valid_endpoint() {
        assert_eq!(endpoint("[::1]:2323").unwrap(), ("::1".into(), 2323));
        assert_eq!(endpoint("board").unwrap().1, 23);
        for bad in ["host:0", "bad name", "h:99999", "x:2:3", "[::]oops"] {
            assert!(endpoint(bad).is_err())
        }
    }
    #[test]
    fn hex_is_atomic() {
        assert_eq!(decode("00 FF 6a").unwrap(), [0, 255, 106]);
        assert!(decode("41 0").is_err());
        assert!(decode("41 zz").is_err());
    }
}
