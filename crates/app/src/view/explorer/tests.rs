use super::{
    GUIDE_LEVELS,
    breadcrumbs::{Crumb, fold_crumbs, seg_width},
    guides::child_guide_state,
    inline_create::{
        dir_label, inline_scroll_target_y, inline_window_bounds, normalize_dir_key,
    },
};
use core::prelude::v1::test;

fn sample(parts: &[&str]) -> Vec<Crumb> {
    let mut cur = String::new();
    parts
        .iter()
        .map(|p| {
            cur.push('/');
            cur.push_str(p);
            ((*p).to_owned(), cur.clone())
        })
        .collect()
}

#[test]
fn short_path_keeps_every_segment_visible() {
    let items = sample(&["mnt", "proj", "src"]);
    let (hidden, visible) = fold_crumbs(items.clone(), "/", 260.);
    assert!(hidden.is_empty());
    assert_eq!(visible, items);
}

#[test]
fn deep_path_folds_leading_ancestors_and_keeps_current_folder() {
    let items = sample(&[
        "mnt",
        "vd2_hdd30t_raid5",
        "guhuanfa",
        "X1015_NEW",
        "operation",
        "alps",
        "kernel",
        "build",
        "abi",
    ]);
    let (hidden, visible) = fold_crumbs(items.clone(), "/", 220.);
    assert!(!hidden.is_empty());
    assert_eq!(visible.last().map(|c| c.0.as_str()), Some("abi"));
    assert_eq!(hidden.len() + visible.len(), items.len());
    assert!(visible.len() >= 2);
}

#[test]
fn huge_single_folder_still_stays_visible() {
    let items = sample(&["mnt", "very_long_directory_name_exceeding_sidebar_width"]);
    let (hidden, visible) = fold_crumbs(items, "/", 140.);
    assert_eq!(hidden.len(), 1);
    assert_eq!(visible.len(), 1);
    assert_eq!(
        visible[0].0,
        "very_long_directory_name_exceeding_sidebar_width"
    );
}

#[test]
fn cjk_segments_use_display_width_and_fold_before_clipping_current() {
    assert!(seg_width("中文目录") > seg_width("abcd"));
    let items = sample(&["项目根目录", "驱动源码", "音频模块", "当前工作目录"]);
    let (hidden, visible) = fold_crumbs(items, "/", 210.);
    assert!(!hidden.is_empty());
    assert_eq!(visible.last().map(|c| c.0.as_str()), Some("当前工作目录"));
}

#[test]
fn normalize_dir_key_handles_empty_root_and_trailing_slashes() {
    assert_eq!(normalize_dir_key(""), ".");
    assert_eq!(normalize_dir_key("."), ".");
    assert_eq!(normalize_dir_key("./"), ".");
    assert_eq!(normalize_dir_key("/"), "/");
    assert_eq!(normalize_dir_key("/srv/app/"), "/srv/app");
    assert_eq!(normalize_dir_key("./src/"), "./src");
}

#[test]
fn child_guide_state_advances_depth_and_keeps_sibling_rail() {
    assert_eq!(child_guide_state(0, 0, false), (1, 0));
    assert_eq!(child_guide_state(1, 0, false), (2, 1));
    assert_eq!(child_guide_state(1, 0, true), (2, 0));
    assert_eq!(
        child_guide_state(GUIDE_LEVELS, 0b101, false),
        (GUIDE_LEVELS, 0b101)
    );
}

#[test]
fn inline_window_bounds_centers_on_anchor_when_tree_is_large() {
    assert_eq!(inline_window_bounds(50, 10, 300), (0, 50));
    assert_eq!(inline_window_bounds(1000, 500, 300), (350, 650));
    assert_eq!(inline_window_bounds(1000, 10, 300), (0, 300));
    assert_eq!(inline_window_bounds(1000, 995, 300), (700, 1000));
}

#[test]
fn dir_label_formats_basename_and_roots() {
    assert_eq!(dir_label("/"), "/");
    assert_eq!(dir_label(""), ".");
    assert_eq!(dir_label("./"), ".");
    assert_eq!(dir_label("/mnt/proj/alps/"), "alps/");
    assert_eq!(dir_label("./rar_path"), "rar_path/");
}

#[test]
fn inline_scroll_target_y_centers_and_clamps() {
    assert_eq!(inline_scroll_target_y(0, 26., 260., 0., 0), 0.);
    assert_eq!(inline_scroll_target_y(2, 26., 260., 0., 40), 0.);
    assert_eq!(inline_scroll_target_y(20, 26., 260., 0., 40), 403.);
    assert_eq!(inline_scroll_target_y(20, 26., 260., 22., 40), 425.);
    assert_eq!(inline_scroll_target_y(39, 26., 260., 0., 40), 780.);
    assert_eq!(inline_scroll_target_y(10, 26., 0., 22., 40), 282.);
}
