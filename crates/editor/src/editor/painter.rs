//! Format painter: the selection toolbar's paint roller takes the format where the selection starts
//! (`Core::pick_format`) and lays it on the next text selected; double-clicked it stays until Esc
//! or a click on it, as in Word. ⌃⌘⇧C / ⌃⌘⇧V take and lay one without it.

use super::core::Brush;
use super::keymap as k;
use super::view::Editor;
use crate::design::color;
use gpui::*;

/// The brush in hand.
pub(crate) struct Painter {
    pub(crate) brush: Brush,
    /// Double-clicked: it paints until Esc.
    pub(crate) keep: bool,
    /// A press on the page since it was taken: its release paints (the press on the button doesn't).
    pub(crate) down: bool,
    /// It has painted (kept): the selection bar stays away so it doesn't cover the next lines.
    pub(crate) painted: bool,
}

impl Editor {
    /// The paint roller pressed: a first click takes the format, the second of a double click keeps
    /// it; pressed while held, it is put down.
    pub(super) fn brush_button(&mut self, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        match &mut self.painter {
            Some(p) if clicks >= 2 => p.keep = true,
            Some(_) => self.painter = None,
            None => self.take_format(clicks >= 2),
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn take_format(&mut self, keep: bool) {
        let Some(mut brush) = self.core.pick_format() else { return };
        // Markdown has no colours to carry (Color is not offered there).
        (brush.text_color, brush.bg_color) = (None, None);
        self.painter = Some(Painter { brush, keep, down: false, painted: false });
    }

    /// A press on the page with the brush in hand: what it selects is painted on release.
    pub(super) fn brush_press(&mut self) {
        if let Some(p) = &mut self.painter {
            p.down = true
        }
    }

    /// The release that ends a press on the page (`brush_press`): the selection, or the word or
    /// block clicked, takes the format.
    pub(super) fn brush_release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.painter else { return };
        if !std::mem::take(&mut p.down) {
            return;
        }
        p.painted = true;
        let (brush, keep) = (p.brush.clone(), p.keep);
        if !keep {
            self.painter = None
        }
        if self.read_only {
            return;
        }
        self.core.paint_format(&brush);
        self.changed(window, cx);
    }

    /// Esc puts the brush down; true when there was one.
    pub(super) fn drop_brush(&mut self, cx: &mut Context<Self>) -> bool {
        if self.painter.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    pub(super) fn on_copy_format(&mut self, _: &k::CopyFormat, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.take_format(false);
        self.copied_format = self.painter.take().map(|p| p.brush);
    }

    pub(super) fn on_paste_format(&mut self, _: &k::PasteFormat, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) || self.read_only {
            return;
        }
        let Some(brush) = self.copied_format.clone() else { return };
        self.core.paint_format(&brush);
        self.changed(window, cx);
    }

    /// The paint roller beside the pointer while the brush is in hand (the platform has no cursor
    /// of the kind).
    pub(super) fn brush_pointer(&self, window: &Window) -> Option<AnyElement> {
        self.painter.as_ref()?;
        let m = window.mouse_position();
        let at = self.rel(point(m.x + px(8.), m.y + px(10.)));
        Some(super::overlays::at(
            at,
            Anchor::TopLeft,
            div()
                .p(px(2.))
                .rounded(px(4.))
                .bg(color::popover())
                .shadow(crate::design::shadow::popover())
                .child(crate::design::icon("paint-roller", 14., color::foreground())),
        ))
    }
}
