//! Ordinary SSH directory hints are untrusted. Only the fixed path "." is
//! resolved here. Explicit project selection is isolated in project.rs.
use super::{
    BAD, Channel, PATH_ERROR, ReadSession, Reader, Result, packet, read_retry, valid_component,
    validate,
};

/// Accept only the browser's internal spelling, not an absolute or shell path.
pub fn validate_directory(path: &str) -> std::result::Result<(), String> {
    validate(path, true)
}

impl ReadSession {
    /// Check the exact leaf, including symlinks and special files omitted by
    /// the browser. Only a missing leaf is eligible. The subsequent upload
    /// still needs the exclusive hard-link operation to prevent races.
    pub fn check_upload_target(
        &mut self,
        host: &str,
        target: &str,
    ) -> std::result::Result<String, String> {
        validate_upload(target)?;
        read_retry(|| {
            self.run(host, |wire| {
                let home = wire.login_directory()?;
                let (path, destination) = upload_paths(&home, target)?;
                wire.check_directories(super::parent(&path))?;
                match wire.lstat(&path) {
                    Err(super::Failure::NotFound) => Ok(Some(destination)),
                    Ok(_) => Ok(None),
                    Err(e) => Err(e),
                }
            })
        })?
        .ok_or_else(|| "目标已存在，未上传。请修改文件名或按 Esc 取消".into())
    }

    /// Keep the directory anchor and the bytes on the same SFTP channel.
    /// A retry repeats both requests, never half of a verification.
    pub fn read_for_review(
        &mut self,
        host: &str,
        path: &str,
    ) -> std::result::Result<(String, String), String> {
        validate(path, false)?;
        read_retry(|| {
            self.run(host, |wire| {
                let home = wire.login_directory()?;
                Ok((home, wire.read_text(path)?))
            })
        })
    }

    /// Convert the SSH path to a login-relative browser path. The result is
    /// never a capability: list/read still LSTAT each component themselves.
    pub fn resolve_directory(
        &mut self,
        host: &str,
        hint: &str,
    ) -> std::result::Result<String, String> {
        if hint.len() > 4096 || hint.is_empty() || hint.contains("//") {
            return Err(PATH_ERROR.into());
        }
        let hint = if hint == "/" {
            hint
        } else {
            hint.strip_suffix('/').unwrap_or(hint)
        };
        if matches!(hint, "." | "~") {
            return Ok(".".into());
        }
        if hint.starts_with('/') {
            if !absolute(hint) {
                return Err(PATH_ERROR.into());
            }
            let home = read_retry(|| self.run(host, Channel::login_directory))?;
            return under_login(&home, hint);
        }
        let tail = hint
            .strip_prefix("./")
            .or_else(|| hint.strip_prefix("~/"))
            .unwrap_or(hint);
        relative(tail)
    }
}

fn validate_upload(target: &str) -> std::result::Result<(), String> {
    let (dir, name) = target.rsplit_once('/').ok_or(PATH_ERROR)?;
    if target.len() > 1024 || target.contains("//") {
        return Err(PATH_ERROR.into());
    }
    if target.starts_with('/') {
        if !absolute(target) {
            return Err(PATH_ERROR.into());
        }
    } else {
        validate_directory(dir)?;
    }
    super::directory_path(".", name).map(|_| ())
}

// Pin the submitted job to the checked absolute destination. The existing
// OpenSSH upload batches open a separate connection for each step.
fn upload_paths(home: &str, target: &str) -> std::result::Result<(String, String), String> {
    let destination = if let Some(tail) = target.strip_prefix("./") {
        format!("{}/{tail}", home.trim_end_matches('/'))
    } else {
        target.to_owned()
    };
    validate_upload(&destination)?;
    let path = under_login(home, &destination)?;
    validate(&path, false)?;
    Ok((path, destination))
}

fn absolute(path: &str) -> bool {
    path == "/"
        || path.strip_prefix('/').is_some_and(|parts| {
            parts
                .split('/')
                .all(|part| part.len() <= 255 && valid_component(part))
        })
}

fn relative(tail: &str) -> std::result::Result<String, String> {
    let dir = format!("./{tail}");
    validate_directory(&dir)?;
    Ok(dir)
}

fn under_login(home: &str, hint: &str) -> std::result::Result<String, String> {
    if hint == home {
        return Ok(".".into());
    }
    let tail = hint
        .strip_prefix(home.strip_suffix('/').unwrap_or(home))
        .and_then(|suffix| suffix.strip_prefix('/'))
        .ok_or("当前目录不在 SFTP 登录目录内，请选择登录目录下的路径")?;
    relative(tail)
}

impl Channel {
    pub(super) fn login_directory(&mut self) -> Result<String> {
        let mut body = Vec::new();
        packet::put(&mut body, b".");
        let reply = self
            .request(packet::REALPATH, body, packet::NAME)?
            .ok_or(BAD)?;
        parse_home(reply)
    }
}

pub(super) fn parse_home(reply: Reader<'_>) -> Result<String> {
    let home = realpath_name(reply)?;
    if !absolute(home) {
        return Err(BAD.into());
    }
    Ok(home.into())
}

pub(super) fn realpath_name(mut reply: Reader<'_>) -> Result<&str> {
    if reply.u32()? != 1 {
        return Err(BAD.into());
    }
    let bytes = reply.string()?;
    reply.string()?; // Ignore the presentation-only long name.
    reply.attrs()?;
    reply.end()?;
    if bytes.len() > 4096 {
        return Err(BAD.into());
    }
    std::str::from_utf8(bytes).map_err(|_| BAD.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::Staging;
    use std::{fs, path::PathBuf};

    #[test]
    fn upload_paths_stay_below_login_and_reject_ambiguous_names() {
        let home = "/home/dev";
        for input in ["./proj/a b.bin", "/home/dev/proj/a b.bin"] {
            validate_upload(input).unwrap();
            assert_eq!(
                upload_paths(home, input).unwrap(),
                ("./proj/a b.bin".into(), "/home/dev/proj/a b.bin".into())
            );
        }
        assert_eq!(upload_paths("/", "./a").unwrap().1, "/a");
        for target in ["/home/dev", "/home/dev2/f", "/tmp/test"] {
            assert!(upload_paths(home, target).is_err());
        }
        for target in [
            "",
            ".",
            "/home/dev/",
            "a",
            "./a/../b",
            "./a//b",
            "./x\ny",
            "./a:*",
            "./a\\b",
            "./ a",
            "//share/path",
            "/home/dev/\u{202e}gif",
        ] {
            assert!(validate_upload(target).is_err(), "{target}");
        }
    }

    #[test]
    fn relative_hints_do_not_open_a_connection() {
        let mut client = ReadSession::default();
        assert!(client.list_connected("fixture", ".").is_err());
        assert_eq!(client.connections(), 0);
        for (hint, expected) in [
            ("~", "."),
            ("~/", "."),
            (".", "."),
            ("./", "."),
            ("目录/子目录", "./目录/子目录"),
            ("~/a b", "./a b"),
            ("./project/", "./project"),
        ] {
            assert_eq!(client.resolve_directory("-reject", hint).unwrap(), expected);
        }
        for hint in [
            "",
            "..",
            "../etc",
            "a/../b",
            "x/./y",
            "x//y",
            "x//",
            "~other/path",
            "/home/dev/../etc",
            "/x/.",
            "//etc",
            "/x/\u{202e}z",
            "/x/a\nb",
            "./a\\b",
            "C:/x",
            "x:stream",
            "./x?",
            "~/../data",
            "/a\0b",
        ] {
            assert_eq!(
                client.resolve_directory("-reject", hint).unwrap_err(),
                PATH_ERROR,
                "{hint:?}"
            );
        }
        assert!(
            client
                .resolve_directory("-reject", &"x".repeat(4097))
                .is_err()
        );
        assert!(
            client
                .resolve_directory("-reject", &"./a".repeat(500))
                .is_err()
        );
        assert_eq!(client.connections(), 0);
    }

    #[test]
    fn login_root_has_an_exact_posix_component_boundary() {
        let root = "/home/dev";
        assert_eq!(under_login(root, root).unwrap(), ".");
        assert_eq!(
            under_login(root, "/home/dev/src/驱动").unwrap(),
            "./src/驱动"
        );
        assert_eq!(under_login("/", "/var/log").unwrap(), "./var/log");
        assert_eq!(under_login("/", "/").unwrap(), ".");
        for hint in [
            "/home/dev2",
            "/home/developer/x",
            "/home/DEV/a",
            "/home",
            "/",
        ] {
            assert!(under_login(root, hint).is_err());
        }
        assert!(under_login(root, &format!("{root}{}", "/a".repeat(49))).is_err());
        for path in ["/home/dev", "src", "./a/", "./../escape", "./a//x"] {
            assert!(validate_directory(path).is_err());
        }
    }

    #[test]
    fn realpath_reply_requires_exactly_one_valid_absolute_name() {
        fn decode(data: &[u8]) -> Result<String> {
            parse_home(packet::decode(data, 1, packet::NAME)?.unwrap())
        }
        fn reply(path: &[u8]) -> Vec<u8> {
            let mut data = vec![packet::NAME, 0, 0, 0, 1, 0, 0, 0, 1];
            packet::put(&mut data, path);
            packet::put(&mut data, b"not a path");
            data.extend_from_slice(&0u32.to_be_bytes());
            data
        }
        assert_eq!(decode(&reply(b"/srv/project")).unwrap(), "/srv/project");
        for path in [
            b"relative".as_slice(),
            b"/a/../b",
            b"/a/",
            b"//",
            b"/\xff",
            b"/a\0b",
        ] {
            assert!(decode(&reply(path)).is_err());
        }
        let mut data = reply(b"/");
        data[8] = 2;
        assert!(decode(&data).is_err());
        data[8] = 1;
        assert!(decode(&data[..data.len() - 1]).is_err());
        data.push(0);
        assert!(decode(&data).is_err());
    }

    #[test]
    #[ignore = "requires FORGETERM_TEST_SFTP_SERVER local OpenSSH subsystem"]
    fn realpath_maps_the_login_root_and_reuses_the_subsystem() {
        let server = PathBuf::from(std::env::var_os("FORGETERM_TEST_SFTP_SERVER").unwrap());
        let fixture = Staging::new().unwrap();
        let dir = fixture.0.join("source tree");
        fs::create_dir(&dir).unwrap();
        let mut session = ReadSession::local_fixture(&server, &fixture.0).unwrap();
        // Ask the server for its native representation. Git's Windows
        // subsystem uses POSIX mount paths rather than drive-letter paths.
        let home = session.run("fixture", Channel::login_directory).unwrap();
        let expected = format!("{home}/source tree");
        assert_eq!(session.resolve_directory("fixture", &home).unwrap(), ".");
        assert!(
            session
                .resolve_directory("fixture", &format!("{home}-other/source tree"))
                .is_err()
        );
        let relative = session.resolve_directory("fixture", &expected).unwrap();
        assert_eq!(relative, "./source tree");
        assert!(session.list("fixture", &relative).unwrap().is_empty());
        let file = format!("{expected}/test.bin");
        assert_eq!(
            session
                .check_upload_target("fixture", "./source tree/test.bin")
                .unwrap(),
            file
        );
        assert!(!dir.join("test.bin").exists());
        fs::write(dir.join("test.bin"), b"keep").unwrap();
        assert!(
            session
                .check_upload_target("fixture", &file)
                .unwrap_err()
                .contains("目标已存在")
        );
        assert_eq!(fs::read(dir.join("test.bin")).unwrap(), b"keep");
        fs::remove_file(dir.join("test.bin")).unwrap();
        assert_eq!(session.connections(), 1);
        session.reset();
        fs::remove_dir(dir).unwrap();
    }
}
