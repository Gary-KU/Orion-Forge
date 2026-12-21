//! Untrusted shell navigation hints. This protocol carries neither an SSH
//! destination nor command text. Only the owning workspace can resolve a path.
use super::cwd::{MAX_TITLE, decode_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenKind {
    File,
    Directory,
    /// Focus an existing editor, falling back to the reported working directory.
    Focus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenTarget {
    /// Absolute UTF-8 POSIX path, still subject to the SSH session's SFTP scope.
    pub path: String,
    /// One-based. Zero on the wire means no requested position.
    pub line: Option<usize>,
    pub col: Option<usize>,
    pub kind: OpenKind,
}

fn coordinate(bytes: &[u8]) -> Option<usize> {
    if !matches!(bytes.len(), 1..=10)
        || !bytes.iter().all(u8::is_ascii_digit)
        || (bytes.len() > 1 && bytes[0] == b'0')
    {
        return None;
    }
    let n = std::str::from_utf8(bytes).ok()?.parse::<usize>().ok()?;
    (n <= i32::MAX as usize).then_some(n)
}

fn path(bytes: &[u8], kind: OpenKind) -> Option<String> {
    let path = decode_path(bytes, false)?;
    if (path.ends_with('/') && (path != "/" || kind == OpenKind::File))
        || path.split('/').skip(1).count() > 64
    {
        return None;
    }
    Some(path)
}

/// Both fields are untrusted. Return the v2 pair only after validating
/// the entire title. Resolving one path against the other belongs to the
/// SSH desk, which knows the user-approved project root.
pub(super) fn parse(body: &[u8]) -> Option<(OpenTarget, Option<String>)> {
    let payload = match body {
        [b'7', b'7', b'7', b';', data @ ..] => data,
        // Some ConPTY versions relay OSC 2 as OSC 0.
        [b'0' | b'2', b';', data @ ..] if data.len() <= MAX_TITLE => data,
        _ => return None,
    };
    let mut fields = payload
        .strip_prefix(b"ForgeTerm-Open;")?
        .split(|b| *b == b';');
    let with_cwd = match fields.next()? {
        b"v1" => false,
        b"v2" if matches!(body.first(), Some(b'0' | b'2')) => true,
        _ => return None,
    };
    let kind = match fields.next()? {
        b"F" => OpenKind::File,
        b"D" => OpenKind::Directory,
        b"P" => OpenKind::Focus,
        _ => return None,
    };
    let line = coordinate(fields.next()?)?;
    let col = coordinate(fields.next()?)?;
    if (line == 0 && col != 0) || (kind != OpenKind::File && line != 0) {
        return None;
    }
    let cwd = if with_cwd {
        // The sender alternates this single bit to defeat ConPTY title
        // deduplication. It has no meaning for routing or authorization.
        if !matches!(fields.next()?, b"0" | b"1") {
            return None;
        }
        Some(path(fields.next()?, OpenKind::Directory)?)
    } else {
        None
    };
    let path = path(fields.next()?, kind)?;
    if fields.next().is_some() {
        return None;
    }
    Some((
        OpenTarget {
            path,
            line: (line != 0).then_some(line),
            col: (col != 0).then_some(col),
            kind,
        },
        cwd,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cwd::Observer;

    #[test]
    fn opens_across_every_split_without_revoking_cwd() {
        for mode in ["777", "2", "0"] {
            for end in ["\x07", "\x1b\\"] {
                for (fields, kind, path, line, col) in [
                    (
                        "F;120;5;/src/main.c",
                        OpenKind::File,
                        "/src/main.c",
                        Some(120),
                        Some(5),
                    ),
                    ("F;120;0;/a%3A2", OpenKind::File, "/a:2", Some(120), None),
                    (
                        "F;0;0;/%E6%96%87%20%252F",
                        OpenKind::File,
                        "/文 %2F",
                        None,
                        None,
                    ),
                    ("D;0;0;/src", OpenKind::Directory, "/src", None, None),
                    ("P;0;0;/", OpenKind::Focus, "/", None, None),
                ] {
                    let seq = format!("\x1b]{mode};ForgeTerm-Open;v1;{fields}{end}");
                    for i in 0..=seq.len() {
                        let mut observer = Observer::default();
                        let (head, tail) = seq.as_bytes().split_at(i);
                        assert_eq!(observer.advance(head), None);
                        if !tail.is_empty() {
                            assert!(observer.open.is_none());
                        }
                        assert_eq!(observer.advance(tail), None);
                        assert_eq!(
                            observer.open,
                            Some(OpenTarget {
                                path: path.into(),
                                line,
                                col,
                                kind,
                            })
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn bundled_title_is_atomic_across_every_split() {
        for mode in ["0", "2"] {
            for end in ["\x07", "\x1b\\"] {
                let frame = format!(
                    "\x1b]{mode};ForgeTerm-Open;v2;F;12;5;1;/mnt/%E4%B8%AD%20%3B;/other/a%3Bb.c{end}"
                );
                for i in 0..frame.len() {
                    let mut observer = Observer::default();
                    let (head, tail) = frame.as_bytes().split_at(i);
                    assert_eq!(observer.advance(head), None);
                    assert!(observer.open.is_none());
                    assert_eq!(observer.advance(tail), Some(Some("/mnt/中 ;".into())));
                    assert_eq!(
                        observer.open,
                        Some(OpenTarget {
                            path: "/other/a;b.c".into(),
                            line: Some(12),
                            col: Some(5),
                            kind: OpenKind::File,
                        })
                    );
                }
            }
        }
    }

    #[test]
    fn consecutive_requests_with_alternating_title_bits_reach_the_same_target() {
        let mut observer = Observer::default();
        for bit in [1, 0, 1] {
            let frame = format!("\x1b]2;ForgeTerm-Open;v2;F;4;5;{bit};/src;/src/a.c\x07");
            assert_eq!(
                observer.advance(frame.as_bytes()),
                Some(Some("/src".into()))
            );
            let target = observer.open.take().unwrap();
            assert_eq!(target.path, "/src/a.c");
            assert_eq!((target.line, target.col), (Some(4), Some(5)));
        }
    }

    #[test]
    fn bundled_title_rejects_both_fields_on_any_error() {
        let mut observer = Observer::default();
        for fields in [
            "F;0;0;/cwd;/file",
            "F;0;0;;/cwd;/file",
            "F;0;0;2;/cwd;/file",
            "F;0;0;00;/cwd;/file",
            "F;0;0;-1;/cwd;/file",
            "F;0;0;%30;/cwd;/file",
            "F;0;0;1;1;/cwd;/file",
            "F;0;0;1;/only",
            "F;0;0;1;/cwd;/src;",
            "F;0;0;1;file://other/path;/file",
            "F;0;0;1;/cwd;/../bad",
            "F;0;0;1;/%2E%2E;/file",
            "F;0;0;1;/%2Fhome;/file",
            "F;0;0;1;/ok;%2Ffile",
            "F;0;0;1;/cwd/;/file",
            "F;0;0;1;/cwd;/",
            "F;0;0;1;/cwd;/file%0a",
            "F;0;0;1;/%E2%80%AE;/ok",
            "D;0;1;1;/cwd;/dir",
            "D;1;0;1;/cwd;/dir",
            "F;0;0;1;/cwd;/file\x18",
        ] {
            let frame = format!("\x1b]0;ForgeTerm-Open;v2;{fields}\x07");
            assert_eq!(observer.advance(frame.as_bytes()), None, "{fields:?}");
            assert!(observer.open.is_none(), "{fields:?}");
        }
        let prefix = "ForgeTerm-Open;v2;D;0;0;0;/mnt;";
        let path = format!("/{}", "x".repeat(255)).repeat(4);
        let title = format!("{prefix}{}", &path[..MAX_TITLE - prefix.len()]);
        assert!(parse(format!("2;{title}").as_bytes()).is_some());
        assert!(parse(format!("2;{title}x").as_bytes()).is_none());
        assert!(parse(format!("777;{title}").as_bytes()).is_none());
        let frames = concat!(
            "\x1b]2;ForgeTerm-Cwd;file://localhost/old\x07",
            "\x1b]2;ForgeTerm-Open;v2;D;0;0;1;/mnt;/mnt/kernel-6.1\x07",
            "\x1b]0;some PS1 title\x07",
        );
        assert_eq!(
            observer.advance(frames.as_bytes()),
            Some(Some("/mnt".into()))
        );
        assert_eq!(observer.open.unwrap().path, "/mnt/kernel-6.1");
    }

    #[test]
    fn rejects_bad_fields_unsafe_paths_and_foreign_authorities() {
        let mut observer = Observer::default();
        for bad in [
            "F;0;0;file://other/path",
            "F;0;0;user@other:/path",
            "F;0;0;//host/share",
            "F;0;0;relative",
            "F;0;0;/",
            "F;0;0;/a/",
            "D;0;0;/a//b",
            "F;0;0;/a;host=evil",
            "F;0;0;/a/..",
            "F;0;0;/%2e%2E/a",
            "F;0;0;/./a",
            "F;0;0;/%2Fetc",
            "F;0;0;/%5C",
            "F;0;0;/a\\b",
            "F;0;0;/%",
            "F;0;0;/%xx",
            "F;0;0;/%ff",
            "F;0;0;/%00",
            "F;0;0;/%0A",
            "F;0;0;/%1B",
            "F;0;0;/a\nb",
            "F;0;0;/%C2%9B",
            "F;0;0;/%E2%80%AE",
            "F;0;0;/%E2%81%A7",
            "F;0;0;/%D8%9C",
            "X;0;0;/a",
            "F;0;1;/a",
            "D;1;0;/a",
            "P;0;2;/a",
            "F;;0;/a",
            "F;-1;0;/a",
            "F;+1;0;/a",
            "F;01;0;/a",
            "F;2147483648;0;/a",
            "F;1;2147483648;/a",
            "F;999999999999999999999999;0;/a",
            "F;1;2",
        ] {
            let frame = format!("\x1b]777;ForgeTerm-Open;v1;{bad}\x07");
            for byte in frame.as_bytes().chunks(1) {
                assert_eq!(observer.advance(byte), None);
            }
            assert_eq!(observer.open, None, "{bad:?}");
        }
        let (ok, cwd) = parse(b"777;ForgeTerm-Open;v1;F;2147483647;1;/file").unwrap();
        assert!(cwd.is_none());
        assert_eq!(ok.line, Some(2_147_483_647));
    }

    #[test]
    fn ignores_plain_titles_nested_cancelled_and_oversized_reports_then_recovers() {
        let mut observer = Observer::default();
        for frame in [
            "ForgeTerm-Open;v1;F;0;0;/a\x07",
            "\x1b]2;label ForgeTerm-Open;v1;F;0;0;/a\x07",
            "\x1b]1;ForgeTerm-Open;v1;F;0;0;/a\x07",
            "\x1b]777;ForgeTerm-Open;v2;F;0;0;/a\x07",
            "\x1b]777;ForgeTerm-Open;v1;F;0;0;/a\x18\x07",
            "\x1b]2;text\x1b]777;ForgeTerm-Open;v1;F;0;0;/a\x07",
            "\x1bP\x1b]777;ForgeTerm-Open;v1;F;0;0;/a\x07\x1b\\",
        ] {
            observer.advance(frame.as_bytes());
            assert!(observer.open.is_none());
        }
        let header = "ForgeTerm-Open;v1;F;0;0;";
        let segment = format!("/{}", "a".repeat(255));
        let full = segment.repeat(4);
        let title = format!("{header}{}", &full[..MAX_TITLE - header.len()]);
        assert!(parse(format!("0;{title}").as_bytes()).is_some());
        assert!(parse(format!("2;{title}x").as_bytes()).is_none());
        assert!(parse(format!("777;{header}{full}").as_bytes()).is_some());
        for bad in [
            format!("{segment}x"),
            format!("{full}/z"),
            "/a".repeat(65),
            "x".repeat(16384),
        ] {
            let frame = format!("\x1b]777;{header}{bad}\x07");
            for chunk in frame.as_bytes().chunks(5) {
                observer.advance(chunk);
            }
            assert!(observer.open.is_none());
        }
        observer.advance(format!("\x1b]777;{header}/ok\x07").as_bytes());
        assert_eq!(observer.open.unwrap().path, "/ok");
    }
}
