//! Cross-module integration tests verifying the newly added desktop LSP pieces
//! compose cleanly across hover, diagnostics, call hierarchy, jump history,
//! FTCZ1 DEFLATE compression, and glibc preflight checks.

use super::{
    call_hierarchy::*, diagnostics::*, ftcz_deflate::*, glibc_check::*, hover::*, jump_history::*,
};
use forge_remote::bundle::compress::{DEFAULT_CHUNK_SIZE, decode_stream, encode_stream};
use std::io::Cursor;
use std::path::PathBuf;

fn diag(line: usize, start_col: usize, severity: DiagSeverity, message: &str) -> DiagEntry {
    DiagEntry {
        line,
        start_col,
        end_col: start_col + 1,
        severity,
        code: None,
        message: message.to_owned(),
    }
}

fn call_node(id: u64, name: &str, path: &str, line: usize, expanded: bool) -> CallNode {
    CallNode {
        id,
        name: name.to_owned(),
        file_label: path.to_owned(),
        path: path.to_owned(),
        line,
        col: 0,
        detail: None,
        expanded,
        loading: false,
        children: Vec::new(),
        is_cycle: false,
    }
}

fn local_point(path: &str, line: usize, col: usize) -> JumpPoint {
    JumpPoint {
        target: JumpTarget::Local {
            path: PathBuf::from(path),
        },
        line,
        col,
    }
}

fn remote_point(host: &str, path: &str, line: usize, col: usize) -> JumpPoint {
    JumpPoint {
        target: JumpTarget::Remote {
            host: host.to_owned(),
            path: path.to_owned(),
        },
        line,
        col,
    }
}

#[test]
fn hover_card_and_state_full_lifecycle() {
    assert!(HoverCard::from_parts(None, "   \r\n\t ".into(), None, 0, 0, 1).is_none());

    let card_v1 = HoverCard::from_parts(
        Some("  int parse_header(const char* buf)  ".into()),
        "\r\nParses one header line.\r\n\r\nReturns 0 on success.\r\n".into(),
        Some("  #define HDR_OK 0 ".into()),
        12,
        4,
        101,
    )
    .expect("non-empty hover card should construct");

    let card_v2 = HoverCard::from_parts(
        Some("void flush_buffer(void)".into()),
        "Flushes pending output.".into(),
        None,
        28,
        8,
        202,
    )
    .expect("second hover card should construct");

    assert_eq!(
        card_v1.signature.as_deref(),
        Some("int parse_header(const char* buf)")
    );
    assert_eq!(card_v1.macro_value.as_deref(), Some("#define HDR_OK 0"));
    assert_eq!(card_v1.compact_doc(1), "Parses one header line.");
    assert!(!card_v1.is_stale(101));
    assert!(card_v1.is_stale(202));

    let mut state = HoverState::default();
    let req1 = state.begin_request();
    let req2 = state.begin_request();
    assert!(req2 > req1);

    // Out-of-order stale response must be rejected.
    assert!(!state.install(req1, card_v1.clone()));
    assert!(state.card.is_none());

    // Current request installs cleanly.
    assert!(state.install(req2, card_v2));
    assert_eq!(
        state.card.as_ref().map(|c| (c.line, c.col, c.anchor_stamp)),
        Some((28, 8, 202))
    );

    // Late stale response still cannot replace the active card.
    assert!(!state.install(req1, card_v1));
    assert_eq!(state.card.as_ref().map(|c| c.anchor_stamp), Some(202));

    // Pinning prevents dismiss_if_unpinned from closing the tooltip.
    state.toggle_pin();
    assert_eq!(state.card.as_ref().map(|c| c.pinned), Some(true));
    state.dismiss_if_unpinned();
    assert!(state.card.is_some());

    // clear() removes even a pinned card and invalidates any in-flight request.
    let inflight = state.begin_request();
    state.clear();
    assert!(state.card.is_none());
    let late = HoverCard::from_parts(Some("int late()".into()), String::new(), None, 1, 1, 303)
        .expect("late card should construct");
    assert!(!state.install(inflight, late));
    assert!(state.card.is_none());
}

#[test]
fn diagnostics_navigation_and_counts_end_to_end() {
    let mut store = BufferDiagnostics::default();
    store.replace(
        2,
        vec![
            diag(10, 4, DiagSeverity::Hint, "hint-10"),
            diag(5, 2, DiagSeverity::Warning, "warn-5"),
            diag(5, 2, DiagSeverity::Error, "err-5"),
            diag(1, 8, DiagSeverity::Info, "info-1"),
            diag(8, 0, DiagSeverity::Warning, "warn-8"),
            diag(14, 3, DiagSeverity::Error, "err-14"),
        ],
    );

    // Stale version update must be ignored.
    store.replace(1, vec![diag(0, 0, DiagSeverity::Error, "stale")]);
    assert_eq!(store.doc_version, 2);
    assert_eq!(store.items.len(), 6);

    // Counts include only errors and warnings (excluding info and hint).
    assert_eq!(store.counts(), (2, 2));

    // Worst severity on each line.
    assert_eq!(store.worst_on_line(0), None);
    assert_eq!(store.worst_on_line(1), Some(DiagSeverity::Info));
    assert_eq!(store.worst_on_line(5), Some(DiagSeverity::Error));
    assert_eq!(store.worst_on_line(8), Some(DiagSeverity::Warning));
    assert_eq!(store.worst_on_line(10), Some(DiagSeverity::Hint));
    assert_eq!(store.worst_on_line(14), Some(DiagSeverity::Error));

    // Forward navigation (F8) with tie preference and wrap-around.
    assert_eq!(
        store.next_after(0, 0).map(|e| e.message.as_str()),
        Some("info-1")
    );
    assert_eq!(
        store.next_after(1, 8).map(|e| e.message.as_str()),
        Some("err-5")
    );
    assert_eq!(
        store.next_after(5, 2).map(|e| e.message.as_str()),
        Some("warn-8")
    );
    assert_eq!(
        store.next_after(14, 3).map(|e| e.message.as_str()),
        Some("info-1")
    );

    // Backward navigation (Shift+F8) with tie preference and wrap-around.
    assert_eq!(
        store.prev_before(0, 0).map(|e| e.message.as_str()),
        Some("err-14")
    );
    assert_eq!(
        store.prev_before(8, 0).map(|e| e.message.as_str()),
        Some("err-5")
    );
    assert_eq!(
        store.prev_before(5, 2).map(|e| e.message.as_str()),
        Some("info-1")
    );
    assert_eq!(
        store.prev_before(1, 8).map(|e| e.message.as_str()),
        Some("err-14")
    );
}

#[test]
fn call_hierarchy_with_cycle_and_direction_reset() {
    let mut model = CallHierarchyModel::new(CallDir::Incoming);
    model.set_root(call_node(1, "dispatch", "src/core.c", 100, true));
    assert!(model.set_children(1, vec![call_node(2, "handle_req", "src/net.c", 42, true)]));

    let mut recursive_edge = call_node(3, "dispatch", "src/core.c", 100, true);
    recursive_edge
        .children
        .push(call_node(4, "pruned_descendant", "src/other.c", 7, false));
    assert!(model.set_children(2, vec![recursive_edge]));

    let rows = model.flatten();
    assert_eq!(rows.len(), 3);
    assert!(!rows[0].is_cycle);
    assert!(!rows[1].is_cycle);
    assert!(rows[2].is_cycle);
    assert!(!rows[2].expanded);
    assert!(!rows[2].has_children);

    // Cycle nodes cannot expand or accept further children.
    assert_eq!(model.toggle_expand(3), Some(false));
    assert!(!model.set_children(3, vec![call_node(5, "never", "src/x.c", 1, false)]));

    // Switching to Outgoing clears stale incoming children and resets selection to root.
    model.selected_id = Some(2);
    model.set_direction(CallDir::Outgoing);
    assert_eq!(model.direction, CallDir::Outgoing);
    assert_eq!(model.selected_id, Some(1));

    let reset_rows = model.flatten();
    assert_eq!(reset_rows.len(), 1);
    assert_eq!(reset_rows[0].id, 1);
    assert!(!reset_rows[0].expanded);
    assert!(!reset_rows[0].has_children);
    assert!(!reset_rows[0].loading);
}

#[test]
fn jump_history_across_remote_and_local_tabs() {
    let mut history = JumpHistory::new();
    let local_main = local_point("/workspace/src/main.c", 12, 2);
    let remote_a = remote_point("host-a", "/srv/app/common.h", 30, 0);
    let remote_b = remote_point("host-b", "/srv/app/common.h", 30, 0);
    let current_local = local_point("/srv/app/common.h", 30, 0);

    history.push(local_main.clone());
    history.push(remote_a.clone());
    history.push(remote_b.clone());
    assert_eq!(history.len(), 3);
    assert!(history.can_go_back());
    assert!(!history.can_go_forward());

    // Back traversal distinguishes remote hosts and local paths even with identical paths.
    assert_eq!(history.go_back(current_local.clone()), Some(remote_b.clone()));
    assert_eq!(history.go_back(remote_b.clone()), Some(remote_a.clone()));
    assert_eq!(history.go_back(remote_a.clone()), Some(local_main.clone()));
    assert_eq!(history.go_back(local_main.clone()), None);

    // Forward traversal round-trips symmetrically.
    assert_eq!(history.go_forward(), Some(remote_a.clone()));
    assert_eq!(history.go_forward(), Some(remote_b.clone()));
    assert_eq!(history.go_forward(), Some(current_local.clone()));
    assert_eq!(history.go_forward(), None);

    // Stepping back and pushing a new branch truncates the forward stack.
    assert_eq!(history.go_back(current_local), Some(remote_b));
    assert!(history.can_go_forward());
    let branch = remote_point("host-a", "/srv/app/worker.c", 88, 6);
    history.push(branch.clone());
    assert!(!history.can_go_forward());
    assert_eq!(history.go_forward(), None);
    assert_eq!(
        history.go_back(local_point("/workspace/src/other.c", 4, 0)),
        Some(branch)
    );
    assert_eq!(history.go_back(remote_point("host-a", "/srv/app/worker.c", 88, 6)), Some(remote_a));
}

#[test]
fn ftcz1_deflate_and_glibc_preflight_compose() {
    let mut header_bytes = Vec::new();
    for i in 0..512 {
        let decl = format!(
            "#ifndef FORGETERM_LSP_TEST_GUARD_{i}\n\
             extern int forgeterm_symbol_entry_{i}(const char *path, unsigned long offset);\n\
             #endif /* FORGETERM_LSP_TEST_GUARD_{i} */\n"
        );
        header_bytes.extend_from_slice(decl.as_bytes());
    }

    let codec = DeflateChunkCodec::default();
    let mut wire = Vec::new();
    let enc = encode_stream(
        &mut Cursor::new(&header_bytes),
        &mut wire,
        header_bytes.len() as u64,
        DEFAULT_CHUNK_SIZE,
        &codec,
    )
    .expect("FTCZ1 deflate encode should succeed");

    assert_eq!(enc.raw_bytes, header_bytes.len() as u64);
    assert_eq!(enc.wire_bytes, wire.len() as u64);
    assert!(enc.ratio() < 0.5, "expected header compression ratio < 0.5, got {:.4}", enc.ratio());

    let mut decoded = Vec::new();
    let dec = decode_stream(&mut Cursor::new(&wire), &mut decoded, &codec)
        .expect("FTCZ1 deflate decode should succeed");
    assert_eq!(decoded, header_bytes);
    assert_eq!(dec, enc);

    let ubuntu2204 = "ldd (Ubuntu GLIBC 2.35-0ubuntu3.8) 2.35\nCopyright (C) 2022 Free Software Foundation, Inc.";
    let ok = preflight_clangd_deploy(Some(ubuntu2204), "x86_64", None);
    assert_eq!(ok.level, PreflightLevel::Ok);
    assert!(ok.recommended_version.is_some());
    assert!(ok.headline.contains("2.35"));

    let centos7 = "ldd (GNU libc) 2.17\nCopyright (C) 2012 Free Software Foundation, Inc.";
    let blocked = preflight_clangd_deploy(Some(centos7), "x86_64", Some((2, 18)));
    assert_eq!(blocked.level, PreflightLevel::Block);
    assert_eq!(blocked.recommended_version, None);
    assert!(blocked.headline.contains("2.17"));
    assert!(blocked.headline.contains("2.18"));

    let blocked_implicit = preflight_clangd_deploy(Some(centos7), "x86_64", None);
    assert_eq!(blocked_implicit.level, PreflightLevel::Block);
    assert_eq!(blocked_implicit.recommended_version, None);
}
