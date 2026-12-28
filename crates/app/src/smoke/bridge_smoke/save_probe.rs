//! Debug-only, isolated local Linux save. Run from a directory containing the
//! Linux forge-remote-agent and sftp-server executables. No network transport.
use super::*;
use std::{os::windows::process::CommandExt, process::Command};

fn wsl(dir: &str) -> Command {
    let mut c = Command::new("wsl.exe");
    c.creation_flags(0x08000000)
        .args(["-d", "Ubuntu", "--cd", dir, "--exec"]);
    c
}
fn check(cmd: &mut Command) -> String {
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{cmd:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
async fn wait_idle(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    for _ in 0..1000 {
        draw(window, cx);
        if view
            .update(cx, |s, _| {
                assert!(
                    s.prompt.is_none() && s.picker.is_none(),
                    "unexpected modal: {}",
                    s.status
                );
                s.jobs.operation.is_none() && s.jobs.transfers.pending() == 0
            })
            .unwrap()
        {
            return;
        }
        Timer::after(Duration::from_millis(12)).await;
    }
    panic!("save fixture timed out");
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let work = check(
        Command::new("wsl.exe")
            .creation_flags(0x08000000)
            .args(["-d", "Ubuntu", "--exec", "/bin/pwd"]),
    );
    let root = check(wsl(work.trim()).args([
        "/bin/sh",
        "-ec",
        r#"
  umask 077
  root=$(mktemp -d /tmp/forge-save.XXXXXXXXXX)
  mkdir -p "$root/home/.local/bin" "$root/home/kernel" "$root/mnt/alps/device"
  cp forge-remote-agent "$root/home/.local/bin/"
  cp sftp-server "$root/home/"
  cd "$root"
  chmod 700 home/.local/bin/forge-remote-agent home/sftp-server
  for path in home/kernel/timer.rs mnt/alps/device/ProjectConfig.mk; do
    dir=$(dirname "$path")
    git init -q --template= "$dir"
    printf 'original\n' > "$path"
    git -C "$dir" add -- "$(basename "$path")"
  done
  pwd
 "#,
    ]));
    let root = root.trim();
    assert!(
        root.strip_prefix("/tmp/forge-save.")
            .is_some_and(|s| s.len() == 10 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
    );
    eprintln!("save_probe: directory={root}");
    for mounted in [false, true] {
        probe(window, view, cx, root, mounted).await;
    }
}

async fn probe(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    root: &str,
    mounted: bool,
) {
    let home = format!("{root}/home");
    let dir = if mounted {
        format!("{root}/mnt/alps/device")
    } else {
        format!("{home}/kernel")
    };
    let leaf = if mounted {
        "ProjectConfig.mk"
    } else {
        "timer.rs"
    };
    let path = if mounted {
        format!("{dir}/{leaf}")
    } else {
        format!("./kernel/{leaf}")
    };
    let read = home.clone();
    let server = move || {
        let mut cmd = wsl(&read);
        cmd.arg("./sftp-server");
        cmd
    };
    let mut wire = forge_remote::browser::ReadSession::probe_fixture(server.clone());
    let scope = mounted.then(|| {
        wire.resolve_project("fixture", &format!("{root}/mnt/alps"))
            .unwrap()
    });
    view.update(cx, |s, cx| {
        if mounted {
            s.act(Action::Select(0), cx);
        } else {
            assert_eq!(s.tabs.len(), 1);
        }
        let Content::Shell(sh) = &mut s.tabs[0].content else {
            panic!()
        };
        let mut desk = bridge::Desk::new("fixture".into());
        if let Some(scope) = scope {
            desk.probe_project(scope);
        }
        sh.desk = Some(Box::new(desk));
        s.jobs.file_worker = files::Worker::probe_fixture(server).unwrap();
        s.jobs.transfers = Transfers::probe_fixture(wire, move |project| {
            let mut cmd = wsl(&home);
            if project {
                cmd.args([
                    "/bin/sh",
                    "-c",
                    &forge_remote_agent::save::project_command(),
                ]);
            } else {
                cmd.args(["./.local/bin/forge-remote-agent", "--save-stdio"]);
            }
            cmd
        });
        s.read_remote(
            RemoteFile {
                host: "fixture".into(),
                path: path.clone(),
            },
            None,
            cx,
        );
    })
    .unwrap();
    wait_idle(window, view, cx).await;
    let index = if mounted { 2 } else { 1 };
    let mut draft = "original\n".to_owned();
    let mut backups = Vec::new();
    let save = Modifiers {
        control: true,
        ..Default::default()
    };
    for (i, text) in ["one ", "two ", "", "conflict "].into_iter().enumerate() {
        if i == 3 {
            check(wsl(&dir).args(["/bin/sh", "-ec", r#"printf external > "$1""#, "probe", leaf]));
        }
        if i < 2 {
            backups.push(draft.clone());
        }
        draft.insert_str(0, text);
        view.update(cx, |s, _| {
            assert_eq!(s.active, index, "{}", s.status);
            assert_eq!(s.desk_index(), Some(0));
            let Content::Code(ed) = &mut s.tabs[index].content else {
                panic!()
            };
            ed.doc.set_cursor(0, 0);
            if !text.is_empty() {
                s.insert(text);
            }
        })
        .unwrap();
        dispatch(window, view, cx, "s", save, false);
        dispatch(window, view, cx, "s", save, true);
        wait_idle(window, view, cx).await;
        view.update(cx, |s, _| {
            eprintln!("save_probe: mounted={mounted} pass={i} status={}", s.status);
            assert_eq!(s.tabs.len(), index + 1);
            assert_eq!(s.active, index);
            assert_eq!(s.tabs[index].remote_file().unwrap().path, path);
            assert_eq!(s.tabs[index].dirty(), i == 3, "{}", s.status);
            let Content::Code(ed) = &s.tabs[index].content else {
                panic!()
            };
            assert_eq!(ed.doc.export_text().unwrap(), draft);
            if i == 3 {
                assert!(s.status.contains("远端原文已变化"));
            }
        })
        .unwrap();
        let actual = check(wsl(&dir).args(["cat", leaf]));
        assert_eq!(actual, if i == 3 { "external" } else { draft.as_str() });
        let list = check(wsl(&dir).args(["ls", "-A"]));
        let mut stored = Vec::new();
        for entry in list.lines() {
            if entry == leaf || entry == ".git" {
                continue;
            }
            assert!(entry.starts_with(".ft-backup-"), "unexpected file {entry}");
            stored.push(check(wsl(&dir).args(["cat", entry])));
        }
        stored.sort();
        backups.sort();
        assert_eq!(stored, backups);
        check(wsl(&dir).args(["/bin/sh","-ec",r#"if git rev-parse --verify --quiet HEAD; then exit 1; fi; test "$(git show ":$1")" = original"#,"probe",leaf]));
    }
    eprintln!(
        "save_probe: mounted={mounted} ctrl_s=true linux_agent=true sftp=true saves=2 backups=2 held_suppressed=true unchanged_noop=true conflict_kept=true no_modal=true no_revision=true no_commit=true"
    );
}
