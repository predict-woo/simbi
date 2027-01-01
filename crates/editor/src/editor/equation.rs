//! Equations: the panel one is written in.

use crate::design::{Popover, Textarea, color};
use crate::editor::core::{Pos, Selection};
use crate::editor::overlays::at;
use crate::editor::view::{Editor, Menu};
use crate::model::BlockId;
use gpui::*;

impl Editor {
    /// The toolbar's Turn into equation: the selected text becomes an inline
    /// equation and its editor opens; other selections get a hint.
    pub(super) fn selection_to_equation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.core.extra.clear();
        self.core.clear_block_sel();
        let Some(p) = self.core.selection_to_equation() else {
            return self.toast_kind(
                crate::design::ToastTone::Info,
                "Only text within one paragraph can become an equation",
                cx,
            );
        };
        self.changed(window, cx);
        self.open_equation_editor(p, window, cx);
    }

    /// Open the LaTeX editor of the equation at `p` (its source selected).
    pub(crate) fn open_equation_editor(&mut self, p: Pos, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src) = self.core.equation_source(p) else { return };
        self.eq_field.update(cx, |f, cx| {
            f.set_text(&src, cx);
            f.select_all_text(cx);
        });
        self.core.clear_block_sel();
        self.core.break_coalescing();
        self.core.sel = Selection { anchor: p, head: Pos::new(p.block, p.offset + crate::model::EQUATION.len()) };
        self.dragging = false;
        self.menu = Some(Menu::Equation { block: p.block, offset: p.offset });
        self.focus_equation_field(8, window, cx);
        cx.notify();
    }

    /// Focus the LaTeX field once its equation is laid out: one just inserted (/ Equation, in a page
    /// or a table cell) has no place yet, so its editor isn't drawn that frame and a focus given
    /// then is dropped, the keys typed next lost.
    pub(crate) fn focus_equation_field(&mut self, tries: u8, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Menu::Equation { block, offset }) = self.menu else { return };
        if tries > 0 && self.cache.borrow().get(&block).and_then(|l| l.equation_bounds(offset)).is_none() {
            return cx.on_next_frame(window, move |e, window, cx| e.focus_equation_field(tries - 1, window, cx));
        }
        let fh = self.eq_field.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
    }

    /// Leave the equation editor with the caret after (or before) it.
    pub(super) fn close_equation_editor(&mut self, after: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Menu::Equation { block, offset }) = self.menu.take() else { return };
        self.core.break_coalescing();
        let o = if after { offset + crate::model::EQUATION.len() } else { offset };
        self.core.sel = Selection::caret(Pos::new(block, o));
        window.focus(&self.focus, cx);
        self.restart_blink(window, cx);
        cx.notify();
    }

    /// The LaTeX editor under an equation.
    pub(super) fn equation_editor(
        &self,
        block: BlockId,
        offset: usize,
        window: &mut Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let Some(b) = self.cache.borrow().get(&block).and_then(|l| l.equation_bounds(offset)) else {
            // Not laid out yet (just inserted): place it next frame.
            window.request_animation_frame();
            return None;
        };
        let focused = self.eq_field.read(cx).is_focused(window);
        let el = Popover::new("equation-editor")
            .w(px(400.))
            .pt(px(16.))
            .px(px(16.))
            .pb(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child({
                // A long source scrolls: it was cut off at 500 with no way to its end. The box
                // doesn't scroll itself, a box inside it does: the focus halo is a child of the box,
                // and as a child of the scrolling one it made a one-line source overflow by 24pt and scroll
                // up out of sight as it was typed, its corners showing as grey patches.
                let h = crate::design::scroll::handle("equation-input");
                let g = crate::design::geo();
                Textarea::new("equation-input-box")
                    .w_full()
                    .min_w_0()
                    .focused(focused)
                    .relative()
                    .flex()
                    .child(
                        div()
                            .id("equation-input")
                            .flex_1()
                            .min_w_0()
                            .overflow_x_hidden()
                            .max_h(px(500. - 2. * g.area_py - 2.))
                            .overflow_y_scroll()
                            .track_scroll(&h)
                            .flex()
                            // the field keeps its own height (stretched to the box, it had nothing to scroll)
                            .items_start()
                            .child(self.eq_field.clone()),
                    )
                    .child(crate::design::scroll::bar("equation-input", &h, g.area_r))
            })
            .child(
                div()
                    .mt(px(8.))
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .text_color(color::muted_foreground())
                    .child("Press Esc to finish"),
            );
        Some(at(self.rel(point(b.left(), b.bottom() + px(4.))), Anchor::TopLeft, el))
    }
}
