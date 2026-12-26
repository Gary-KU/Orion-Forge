//! Opt-in OpenSSH integration test. The host is a validated SSH alias, never
//! interpolated into the fixed shell command. No files, swap, plugins or viminfo.
use super::*;
use std::time::Instant;

const COMMAND: &str = r#"export TERM=xterm-256color LC_ALL=C.UTF-8; vim -Nu NONE -i NONE -n -X --noplugin -c 'set noshowmode noerrorbells' -c 'nnoremap <C-O> gg0COKO<Esc>' -c 'nnoremap <C-K> gg0COKK<Esc>' -c 'nnoremap <C-P> gg0COKP<Esc>' -c 'nnoremap <S-Tab> gg0COKT<Esc>' -c 'nnoremap <F6> gg0COKF<Esc>' -c 'nnoremap <F8> gg0COKE<Esc>' -c 'normal! iVIMREADY' && printf '\nREADYBURST\n' && read -r trigger && awk 'BEGIN{for(i=1;i<=12000;i++)printf "%06d build: compiling arch/arm64/kernel/sample.c [probe] objects ready\n", i}' && printf '\nBURSTEND\n' && read -r done"#;

fn press(window: AnyWindowHandle, cx: &mut AsyncApp, key: &str) {
    cx.update_window(window, |_, w, cx| {
        w.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
    })
    .unwrap();
}

async fn wait(
    window: AnyWindowHandle,
    view: &Entity<Workspace>,
    cx: &mut AsyncApp,
    marker: &str,
) -> u128 {
    let start = Instant::now();
    loop {
        Timer::after(Duration::from_millis(2)).await;
        #[cfg(windows)]
        pull_smoke::draw_pending(window, view, cx);
        #[cfg(not(windows))]
        draw(window, cx);
        let (hit, alt, route) = view
            .update(cx, |s, _| {
                let Content::Shell(sh) = &s.tabs[1].content else {
                    panic!("expected SSH tab")
                };
                (
                    sh.frame.lines.iter().any(|row| {
                        row.iter()
                            .map(|r| r.text.as_str())
                            .collect::<String>()
                            .contains(marker)
                    }),
                    sh.term.alternate_screen(),
                    s.focus_route(),
                )
            })
            .unwrap();
        assert_eq!(
            route,
            crate::focus::Route::Workspace,
            "intercepted {marker}"
        );
        if hit {
            if marker == "VIMREADY" {
                eprintln!("Vim ready alternate_screen={alt}");
            }
            return start.elapsed().as_micros();
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timeout {marker} alt={alt}"
        );
    }
}

pub(super) async fn run(window: AnyWindowHandle, view: &Entity<Workspace>, cx: &mut AsyncApp) {
    let host =
        std::env::var("FORGETERM_VIM_HOST").expect("set FORGETERM_VIM_HOST to a trusted SSH alias");
    let mut spec = remote::ssh(&host).unwrap();
    spec.args.splice(
        0..0,
        [
            "-tt",
            "-oBatchMode=yes",
            "-oStrictHostKeyChecking=yes",
            "-oClearAllForwardings=yes",
            "-oForwardAgent=no",
            "-oUpdateHostKeys=no",
            "-oPermitLocalCommand=no",
            "-oConnectTimeout=6",
        ]
        .map(str::to_owned),
    );
    spec.args.push(COMMAND.to_owned());
    view.update(cx, |s, cx| {
        assert_eq!(s.tabs.len(), 1);
        s.launch_session(
            "SSH probe".into(),
            Ok(spec),
            Some((host, bridge::Protocol::Ssh)),
            cx,
        );
        assert_eq!(s.active, 1, "{}", s.status);
    })
    .unwrap();
    draw(window, cx);
    wait(window, view, cx, "VIMREADY").await;
    for (key, marker) in [
        ("ctrl-o", "OKO"),
        ("ctrl-k", "OKK"),
        ("ctrl-p", "OKP"),
        ("shift-tab", "OKT"),
        ("f6", "OKF"),
        ("f8", "OKE"),
    ] {
        press(window, cx, key);
        let us = wait(window, view, cx, marker).await;
        eprintln!("vim {key} {us}us");
    }
    press(window, cx, "i");
    press(window, cx, "ctrl-[");
    press(window, cx, "ctrl-o");
    wait(window, view, cx, "OKO").await;
    press(window, cx, "ctrl-f6");
    draw(window, cx);
    press(window, cx, "escape");
    press(window, cx, "a");
    let mut times = Vec::new();
    let mut mark = String::from("O");
    for _ in 0..30 {
        press(window, cx, "x");
        mark.push('x');
        times.push(wait(window, view, cx, &mark).await);
    }
    times.sort_unstable();
    eprintln!("vim insert n=30 p50={}us p95={}us", times[14], times[28]);
    press(window, cx, "escape");
    // Test native Vim behavior separately from the key transport markers.
    view.update(cx, |s, _| {
        s.insert(":nunmap <C-O>\r:call setline(1, ['FIRSTPROBE','LASTPROBE'])\rggG")
    })
    .unwrap();
    wait(window, view, cx, "LASTPROBE").await;
    press(window, cx, "ctrl-o");
    view.update(cx, |s, _| s.insert("I")).unwrap();
    press(window, cx, "z");
    wait(window, view, cx, "zFIRSTPROBE").await;
    press(window, cx, "ctrl-[");
    view.update(cx, |s, _| s.insert("GoLAS")).unwrap();
    press(window, cx, "ctrl-p");
    press(window, cx, "ctrl-y");
    press(window, cx, "escape");
    view.update(cx, |s, _| {
        s.insert(":echo getline(3) ==# 'LASTPROBE' ? 'NATIVE'.'PASS' : 'FAILED'\r")
    })
    .unwrap();
    wait(window, view, cx, "NATIVEPASS").await;
    press(window, cx, "a");
    press(window, cx, "ctrl-k");
    press(window, cx, "a");
    press(window, cx, "e");
    press(window, cx, "escape");
    view.update(cx, |s, _| {
        s.insert(
            ":echo char2nr(strcharpart(getline(3), 9, 1)) == 230 ? 'DIGRAPH'.'PASS' : 'FAILED'\r",
        )
    })
    .unwrap();
    wait(window, view, cx, "DIGRAPHPASS").await;
    eprintln!("vim native jump + insert completion + digraph + ctrl-[ passed");
    view.update(cx, |s, _| s.insert(":qa!\r")).unwrap();
    wait(window, view, cx, "READYBURST").await;
    press(window, cx, "enter");
    let elapsed = wait(window, view, cx, "BURSTEND").await;
    eprintln!("ssh 12000 rows to frame {elapsed}us");
    press(window, cx, "enter");
}
