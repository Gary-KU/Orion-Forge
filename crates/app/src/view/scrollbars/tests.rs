use super::*;
use core::prelude::v1::test;

#[test]
fn horizontal_extent_accounts_for_tabs_wide_glyphs_and_combining_marks() {
    let empty_folds = forge_editor::folding::FoldState::new();
    let doc = Document::from_remote("中文\te\u{301}Z").unwrap();
    assert_eq!(max_columns(&doc, &empty_folds, 4), 10);
    assert_eq!(max_columns(&doc, &empty_folds, 8), 10);
    let tabbed = Document::from_remote("abc\tZ").unwrap();
    assert_eq!(max_columns(&tabbed, &empty_folds, 4), 5);
    assert_eq!(max_columns(&tabbed, &empty_folds, 8), 9);
    let empty = Document::from_remote("").unwrap();
    assert_eq!(max_columns(&empty, &empty_folds, 4), 0);
}

#[test]
fn track_click_centers_and_thumb_grab_preserves_pointer_offset_on_both_axes() {
    let pane = box_at(300., 80., 970., 481.);
    for axis in [Axis::Horizontal, Axis::Vertical] {
        let t = Track::new(pane, axis, Span::rows(9_000, 10_000, 32), true).unwrap();
        assert_eq!(t.length, MIN_THUMB);
        let pointer = |at: f32| t.bounds.origin.apply_along(axis, |v| v + px(at));
        let press = pointer(t.thumb + 4.);
        let drag = t.grab(press);
        assert!((drag.position(press) - 9_000.).abs() < 0.01);
        assert_eq!(drag.position(pointer(-150.)), 0.);
        assert_eq!(drag.position(pointer(1500.)), 10_000.);
        let mid = t.bounds.center();
        assert!((t.grab(mid).position(mid) - 5_000.).abs() < 0.01);
    }
}

#[test]
fn hit_targets_leave_resize_handles_and_the_other_axis_free() {
    let pane = box_at(300., 80., 970., 481.);
    let span = Span::rows(0, 1, 800);
    let x = Track::new(pane, Axis::Horizontal, span, true).unwrap();
    let y = Track::new(pane, Axis::Vertical, span, true).unwrap();
    assert!(x.bounds.right() < y.bounds.left() && y.bounds.bottom() < x.bounds.top());
    assert!(x.bounds.left() > pane.left() + px(4.));
    assert!(x.travel > 0. && y.travel > 0.);
    for axis in [Axis::Horizontal, Axis::Vertical] {
        assert!(Track::new(pane, axis, Span::rows(0, 0, 80), false).is_none());
        assert!(Track::new(box_at(0., 0., 8., 8.), axis, span, false).is_none());
    }
}

#[test]
fn timeout_respects_latest_input_hover_drag_and_replaced_owners() {
    let now = Instant::now();
    let id = Rc::new(());
    let mut bars = Scrollbars {
        owner: Some(Owner::Grid(2, Rc::downgrade(&id))),
        deadline: Some(now + HOLD),
        armed: true,
        ..Default::default()
    };
    assert_eq!(bars.remaining(now), Some(Duration::from_secs(5)));
    assert_eq!(bars.remaining(now + HOLD), None);
    bars.deadline = Some(now + HOLD + Duration::from_secs(2));
    assert_eq!(bars.remaining(now + HOLD), Some(Duration::from_secs(2)));
    bars.hot = Some(Axis::Vertical);
    assert!(bars.remaining(now).is_none());
    bars.hot = None;
    let t = Track::new(
        box_at(0., 0., 100., 100.),
        Axis::Vertical,
        Span::rows(1, 5, 4),
        false,
    )
    .unwrap();
    bars.grab = Some(t.grab(t.bounds.center()));
    assert!(bars.remaining(now).is_none());
    assert!(!bars.showing(&Owner::Grid(3, Rc::downgrade(&id))));
    assert!(!bars.showing(&Owner::Grid(2, Rc::downgrade(&Rc::new(())))));
    bars.reset_grid(1);
    assert!(bars.grab.is_some());
    bars.reset_grid(2);
    assert!(bars.grab.is_none() && bars.owner.is_none() && bars.deadline.is_none());
    assert!(
        bars.armed,
        "reuse the sleeping timer instead of spawning twice"
    );
    let list = Owner::Git(UniformListScrollHandle::default());
    assert!(list.same(&list.clone()));
    assert!(!list.same(&Owner::Git(UniformListScrollHandle::default())));
}
