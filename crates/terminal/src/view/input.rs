//! What is typed, composed, pasted and dropped into the terminal.

use std::ops::Range;

use gpui_kit::{
    Bounds, ClipboardEntry, ClipboardItem, Context, EntityInputHandler, ExternalPaths, KeyDownEvent, KeyUpEvent,
    Pixels, Point, UTF16Selection, Window,
};
use libghostty_vt::key::Action;

use super::{Copy, Paste, SelectAll, TerminalView};
use crate::{
    composition::Composition,
    keys::{KeyInput, KeyRoute, OptionKey},
};

impl TerminalView {
    pub(super) fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.typing = None;
        if self.exit_status.is_some() {
            return;
        }
        match KeyRoute::new(&event.keystroke, event.is_held, self.option_key) {
            KeyRoute::Host => {}
            KeyRoute::TextInput(input) => self.typing = Some(input),
            KeyRoute::Program(input) => {
                self.type_key(&input, cx);
                cx.stop_propagation();
            }
        }
    }

    /// Programs can ask to be told when a key is let go. The engine sends nothing to those that did not.
    pub(super) fn key_up(&mut self, KeyUpEvent { keystroke }: &KeyUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if !keystroke.modifiers.platform {
            let input = KeyInput::new(keystroke, Action::Release, self.option_key);
            self.pty.write(self.screen.encode_key(&input, self.option_key));
        }
    }

    fn type_key(&mut self, input: &KeyInput, cx: &mut Context<Self>) {
        let bytes = self.screen.encode_key(input, self.option_key);
        self.send_input(bytes, cx);
    }

    /// Sends what the user entered, and brings the place it goes to into view.
    fn send_input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if bytes.is_empty() {
            return;
        }
        self.pty.write(bytes);
        self.screen.clear_selection();
        self.screen.scroll_to_bottom();
        // A cursor that moves is easier to follow while it does not blink.
        self.blink = None;
        cx.notify();
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        match self.screen.selected_text() {
            Some(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            None => cx.propagate(),
        }
    }

    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.screen.select_all();
        cx.notify();
    }

    pub(super) fn paste_clipboard(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        if let Some(text) = item.text() {
            self.paste_text(&text, cx);
        } else if item.entries().iter().any(|entry| matches!(entry, ClipboardEntry::Image(_))) {
            // A picture cannot go through a terminal. Programs that take one read it from the clipboard themselves, and
            // look there when Control-V is pressed.
            self.type_key(&KeyInput::control_v(), cx);
        }
    }

    /// Enters text as if it was pasted: programs that can tell will not run it.
    pub fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let bytes = self.screen.encode_paste(text);
        self.send_input(bytes, cx);
    }

    pub(super) fn drop_files(&mut self, files: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<String> = files.paths().iter().map(|path| shell_quoted(&path.to_string_lossy())).collect();
        self.paste_text(&paths.join(" "), cx);
        window.focus(&self.focus, cx);
    }

    fn composition_bounds(&mut self, range: Range<usize>, window: &Window) -> Option<Bounds<Pixels>> {
        let metrics = self.metrics?;
        let cursor = self.screen.frame().cursor?;
        let origin = self.area.origin + metrics.cell_origin(cursor.position());
        let Some(composition) = &self.composition else {
            return Some(Bounds::new(origin, metrics.cell));
        };
        let color = self.theme.colors.foreground.into();
        let line = composition.layout(origin, self.area, &self.theme, color, &metrics, window);
        Some(composition.bounds_for(range, &line))
    }
}

/// The system's text input: everything that types characters, from the keyboard to dictation.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        // The program's own text is out of reach. Only what is being composed can be asked about.
        let composition = self.composition.as_ref()?;
        let all = composition.range();
        let range = range.start.min(all.end)..range.end.min(all.end);
        let units: Vec<u16> = composition.text.encode_utf16().skip(range.start).take(range.len()).collect();
        *adjusted = Some(range);
        String::from_utf16(&units).ok()
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let range = self.composition.as_ref().map_or(0..0, |composition| composition.selected.clone());
        Some(UTF16Selection { range, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composition.as_ref().map(Composition::range)
    }

    /// Keeps the text as it is, which here means sending it.
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(composition) = self.composition.take() {
            self.type_key(&KeyInput::text(composition.text.as_ref()), cx);
            cx.notify();
        }
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        if self.composition.take().is_some() {
            cx.notify();
        }
        // The key that was pressed says more than its text to a program that can tell keys apart. It does not speak for
        // text that several keys composed.
        let input = self.typing.take().filter(|input| input.text.as_deref() == Some(text));
        if !text.is_empty() {
            self.type_key(&input.unwrap_or_else(|| KeyInput::text(text)), cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.typing = None;
        self.composition = (!text.is_empty()).then(|| Composition::new(text, selected));
        self.screen.scroll_to_bottom();
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.composition_bounds(range, window)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }

    /// Input methods type with Option as well, and would take the key before the terminal sees it.
    fn accepts_text_input(&self, window: &mut Window, _: &mut Context<Self>) -> bool {
        !(window.modifiers().alt && self.option_key == OptionKey::Alt)
    }
}

/// Protects a path from the shell, the way dragging a file into other terminals does.
fn shell_quoted(path: &str) -> String {
    let mut quoted = String::with_capacity(path.len());
    for character in path.chars() {
        if character.is_ascii() && !character.is_ascii_alphanumeric() && !"/._-+:,@%=".contains(character) {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_paths_are_quoted_for_the_shell() {
        assert_eq!(shell_quoted("/tmp/a b/It's (1).png"), "/tmp/a\\ b/It\\'s\\ \\(1\\).png");
        assert_eq!(shell_quoted("/tmp/메모.txt"), "/tmp/메모.txt");
    }
}
