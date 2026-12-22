use gpui::{Div, Stateful, WindowControlArea, div, prelude::*};

/// GPUI 0.2.2 focuses hovered ancestors on mouse-down, which prevents
/// DefWindowProc from receiving the native caption action. End hit testing
/// at the control itself, leaving adjacent menu and tab targets untouched.
pub(crate) fn native_caption(id: &'static str, area: WindowControlArea) -> Stateful<Div> {
    div().id(id).occlude().window_control_area(area)
}
