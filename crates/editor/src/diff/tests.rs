use super::*;
use std::time::Instant;

#[test]
fn exact_rows_and_separated_hunks() {
    let old = "0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n";
    let new = old
        .replace("3\n4\n", "edit\n")
        .replace("11\n", "added\n11\n");
    let d = compare(old, &new);
    assert_eq!((d.removed, d.added, d.truncated), (2, 2, false));
    let data: Vec<_> = d
        .rows
        .iter()
        .filter(|r| r.old.is_some() || r.new.is_some())
        .map(|r| (r.old.unwrap_or(0), r.new.unwrap_or(0), r.text.as_str()))
        .collect();
    assert_eq!(
        data,
        vec![
            (2, 2, "1"),
            (3, 3, "2"),
            (4, 0, "3"),
            (5, 0, "4"),
            (0, 4, "edit"),
            (6, 5, "5"),
            (7, 6, "6"),
            (10, 9, "9"),
            (11, 10, "10"),
            (0, 11, "added"),
            (12, 12, "11"),
            (13, 13, "12")
        ]
    );
    assert_eq!(d.rows.len(), data.len() + 3);
}

#[test]
fn mixed_endings_and_missing_final_newline_are_visible() {
    assert!(compare("", "").rows.is_empty());
    assert!(compare("x\r\n", "x\r\n").rows.is_empty());
    let d = compare("中\r\n文\n", "中\n文");
    assert_eq!((d.removed, d.added, d.truncated), (2, 2, false));
    assert!(d.rows[0].text.contains("CRLF"));
    assert!(d.rows[2].text.contains("LF"));
    assert!(d.rows[3].text.contains("无换行"));
    let d = compare("hello\rworld", "hello\rWorld");
    assert_eq!((d.removed, d.added), (1, 1));
    assert_eq!(d.rows[1].old, Some(2));
    let d = compare("", "\n");
    assert_eq!((d.removed, d.added, d.rows.len()), (0, 1, 1));
    assert_eq!(d.rows[0].new, Some(1));
}

#[test]
fn long_utf8_and_control_text_stays_on_one_visual_row() {
    let line = format!("\u{feff}a\u{202e}\u{001b}\t{}\n", "🦀".repeat(10000));
    let d = compare("", &line);
    assert!(d.truncated);
    let row = &d.rows[0];
    assert!(row.text.contains("长行"));
    assert!(
        !row.text
            .contains(['\u{feff}', '\u{202e}', '\u{001b}', '\t'])
    );
    assert!(row.text.len() < MAX_TEXT + 64);
    assert_eq!(line.len(), 40010);
}

#[test]
fn over_budget_does_not_mask_either_side() {
    let old = "x\n".repeat(3000);
    let new = "y\n".repeat(3000);
    let d = compare(&old, &new);
    assert_eq!((d.removed, d.added, d.truncated), (3000, 3000, true));
    assert!(d.rows.len() <= MAX_ROWS);
    assert!(d.rows[0].text.contains("整段替换"));
    assert!(d.rows.iter().any(|r| r.old == Some(3000)));
    assert!(d.rows.iter().any(|r| r.new == Some(3000)));
    let d = compare("", &"x".repeat(MAX_BYTES + 1));
    assert!(d.truncated && d.rows[0].text.contains("1 MiB"));
}

// Exhaustively compare edit counts with a small dynamic programming oracle.
// For these small cases unchanged lines can be omitted; the changed lines
// alone must still describe a transformation preserving the exact subsequence.
#[test]
fn minimal_edits_and_valid_alignment_on_repeated_lines() {
    let samples: Vec<String> = (1..64u32)
        .map(|bits| {
            (0..bits.ilog2())
                .map(|i| if bits & (1 << i) == 0 { "a\n" } else { "b\n" })
                .collect()
        })
        .collect();
    for old in &samples {
        for new in &samples {
            let d = compare(old, new);
            assert!(!d.truncated);
            let a: Vec<_> = old.lines().collect();
            let b: Vec<_> = new.lines().collect();
            let mut lcs = [[0usize; 6]; 6];
            for (i, x) in a.iter().enumerate() {
                for (j, y) in b.iter().enumerate() {
                    lcs[i + 1][j + 1] = if x == y {
                        lcs[i][j] + 1
                    } else {
                        lcs[i + 1][j].max(lcs[i][j + 1])
                    };
                }
            }
            let keep = lcs[a.len()][b.len()];
            assert_eq!((d.removed, d.added), (a.len() - keep, b.len() - keep));
            let mut aa = a.clone();
            let mut bb = b.clone();
            for row in d.rows.iter().rev() {
                if let Some(x) = row.old {
                    assert_eq!(a[x - 1], row.text);
                    if row.new.is_none() {
                        aa.remove(x - 1);
                    }
                }
                if let Some(y) = row.new {
                    assert_eq!(b[y - 1], row.text);
                    if row.old.is_none() {
                        bb.remove(y - 1);
                    }
                }
            }
            assert_eq!(aa, bb);
            assert_eq!(aa.len(), keep);
        }
    }
}

#[test]
fn full_size_dense_sparse_and_unrelated_inputs() {
    for (case, a, b) in [
        ("dense", "\n".repeat(MAX_BYTES), "\n".repeat(MAX_BYTES - 1)),
        (
            "sparse",
            format!("a\n{}z\n", "\n".repeat(MAX_BYTES - 4)),
            format!("b\n{}x\n", "\n".repeat(MAX_BYTES - 4)),
        ),
        (
            "disjoint",
            "a\n".repeat(MAX_BYTES / 2),
            "b\n".repeat(MAX_BYTES / 2),
        ),
        ("long", "x".repeat(MAX_BYTES), "y".repeat(MAX_BYTES)),
    ] {
        let start = Instant::now();
        let d = compare(&a, &b);
        eprintln!(
            "diff {case}: {:?} rows={} added={} removed={} truncated={}",
            start.elapsed(),
            d.rows.len(),
            d.added,
            d.removed,
            d.truncated
        );
        assert!(d.rows.len() <= MAX_ROWS);
        match case {
            "dense" => assert_eq!((d.removed, d.added, d.truncated), (1, 0, false)),
            "sparse" => assert_eq!((d.removed, d.added, d.truncated), (2, 2, false)),
            "disjoint" => assert_eq!(
                (d.removed, d.added, d.truncated),
                (MAX_BYTES / 2, MAX_BYTES / 2, true)
            ),
            _ => assert_eq!((d.removed, d.added, d.truncated), (1, 1, true)),
        }
    }
}

#[test]
fn block_scan_locates_edits_around_boundaries_and_the_last_partial_block() {
    for offset in [1, 255, 256, 257, 258, 510, 511, 512, 513, 990] {
        let top = "a\r\n".repeat(offset);
        let tail = "b\n".repeat(1024 - offset);
        for replacement in ["y", "更长"] {
            let d = compare(
                &format!("{top}x\n{tail}"),
                &format!("{top}{replacement}\n{tail}"),
            );
            assert_eq!((d.removed, d.added, d.truncated), (1, 1, false));
            let changed = d
                .rows
                .iter()
                .find(|row| row.new.is_some() && row.old.is_none())
                .unwrap();
            assert_eq!(
                (changed.new, changed.text.as_str()),
                (Some(offset + 1), replacement)
            );
        }
    }
}

#[test]
fn row_budget_keeps_counts_for_hunks_past_the_preview() {
    let a: String = (0..128)
        .map(|i| format!("old\n{i}\n1\n2\n3\n4\n5\n"))
        .collect();
    let d = compare(&a, &a.replace("old", "new"));
    assert_eq!((d.removed, d.added, d.truncated), (128, 128, true));
    assert_eq!(d.rows.len(), MAX_ROWS);
    assert!(d.rows.last().unwrap().text.contains("行数上限"));
}
