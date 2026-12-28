use super::*;
use std::ops::Range;

// GPUI on Windows routes committed WM_CHAR and IME results here. Preedit
// text must never be sent to a shell until the input method commits it.
impl EntityInputHandler for Workspace {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text: Vec<u16> = self.interaction.marked.encode_utf16().collect();
        let slice = text.get(r.clone())?;
        *actual = Some(r);
        String::from_utf16(slice).ok()
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.interaction.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.interaction.marked.is_empty())
            .then(|| 0..self.interaction.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.interaction.marked.clear();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.weather.preview_sky().is_some() {
            return;
        }
        self.interaction.marked.clear();
        if self.welcome.is_none() && !text.is_empty() && !text.contains(char::is_control) {
            self.insert_text(text, true);
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() || !self.accepts_text_input() {
            if !self.interaction.marked.is_empty() {
                self.interaction.marked.clear();
                cx.notify();
            }
            return;
        }
        self.interaction.marked = text.into();
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.focus_route() == Route::TerminalSearch {
            return None;
        }
        let mut bounds = self.interaction.ime;
        if self.prompt.is_none() && !self.drawer_focused() && !self.interaction.marked.is_empty() {
            let cell = self.face(self.active).cell();
            let extra = ime_columns(&self.interaction.marked, range.start) as f32 * cell;
            bounds.origin.x = (bounds.origin.x + px(extra))
                .min(self.origin.x + px(f32::from(self.grid.0.saturating_sub(1)) * cell));
        }
        Some(bounds)
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
