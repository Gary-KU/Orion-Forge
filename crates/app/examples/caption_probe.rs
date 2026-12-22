//! Manual test for real mouse capture, which PostMessage cannot simulate.
//! cargo run --locked --offline -p forgeterm --example caption_probe
//! The right half uses the shipped hitbox. The left is the original control.
use gpui::{prelude::*, *};
#[path = "../src/view/caption.rs"]
mod caption;

struct Probe {
    focus: FocusHandle,
    start: Point<Pixels>,
    client_caption: bool,
}

// The standalone probe is the root of its own window. It never owns a
// terminal session or an unsaved document that could block closing it.
#[cfg(target_os = "linux")]
type Workspace = Probe;

#[cfg(target_os = "linux")]
impl Probe {
    fn allow_window_close(&mut self, _: bool, _: &mut Context<Self>) -> bool {
        true
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let delta = window.bounds().origin - self.start;
        let root = div()
            .size_full()
            .bg(rgb(0x19191b))
            .text_color(rgb(0xe6e3dc))
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .child(
                div()
                    .flex()
                    .h(px(50.))
                    .child(
                        div()
                            .id("before")
                            .window_control_area(WindowControlArea::Drag)
                            .flex_1()
                            .h_full()
                            .bg(rgb(0x34373c))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("Original"),
                    )
                    .child(
                        caption::native_caption("after", WindowControlArea::Drag)
                            .flex_1()
                            .h_full()
                            .bg(rgb(0x40574d))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("Fixed"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(format!(
                        "Window displacement    x {:+.0}    y {:+.0}",
                        f32::from(delta.x),
                        f32::from(delta.y)
                    )),
            );
        caption::frame(root, window, self.client_caption)
    }
}

fn main() {
    Application::new().run(|cx| {
        let bounds = Bounds::centered(None, size(px(540.), px(180.)), cx);
        cx.on_window_closed(|cx| cx.quit()).detach();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                #[cfg(target_os = "linux")]
                window_decorations: Some(WindowDecorations::Client),
                titlebar: Some(TitlebarOptions {
                    title: Some("GPUI Caption Probe".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                #[cfg(target_os = "linux")]
                let client_caption = caption::configure(window, cx.compositor_name());
                #[cfg(not(target_os = "linux"))]
                let client_caption = false;
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus);
                    cx.observe_window_bounds(window, |_, _, cx| cx.notify())
                        .detach();
                    Probe {
                        focus,
                        start: window.bounds().origin,
                        client_caption,
                    }
                })
            },
        )
        .unwrap();
    });
}
