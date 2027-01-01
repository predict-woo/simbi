//! The page: a scrolling list of lines, and what floats over it.

use std::rc::Rc;

use gpui_kit::{
    component::{ActiveTheme as _, menu::ContextMenuExt as _, scroll::ScrollableElement as _},
    prelude::*,
    *,
};

use super::Editor;
use crate::{actions::KEY_CONTEXT, edge_fades, style};

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Every line drawn in this frame leaves its layout again.
        self.layouts.borrow_mut().clear();
        self.block_bounds.borrow_mut().clear();
        if self.reveal_caret
            && let Some(line) = self.line_of(self.core.sel.head.block)
        {
            self.list.scroll_to_reveal_item(line);
        }
        let editor = cx.entity();
        let page = list(self.list.clone(), cx.processor(Self::render_line)).size_full().py(style::PAGE_TOP);

        let text = div()
            .id("markdown-editor")
            .test_support()
            .role(Role::MultilineTextInput)
            .aria_label(self.options.label.clone())
            .aria_placeholder(self.options.placeholder.clone())
            .a11y_synthetic_children({
                let (text, selection, is_read_only) = (self.spoken_text(window), self.core.sel, self.read_only);
                move |builder| {
                    if let Some(text) = text {
                        text.push(selection, builder);
                    }
                    if is_read_only {
                        builder.parent_node().set_read_only();
                    }
                }
            })
            .on_a11y_action(AccessibleAction::SetTextSelection, {
                let editor = cx.weak_entity();
                move |data, _, cx| {
                    // Nothing to select in an editor that is gone.
                    _ = editor.update(cx, |this, cx| this.select_spoken(data, cx));
                }
            })
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .cursor_text()
            .on_action(cx.listener(Self::on_move))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(Self::on_newline))
            .on_action(cx.listener(Self::on_soft_newline))
            .on_action(cx.listener(Self::on_indent))
            .on_action(cx.listener(Self::on_outdent))
            .on_action(cx.listener(Self::on_cancel))
            .on_action(cx.listener(Self::on_select_all))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_cut))
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_paste_plain))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::on_toggle_format))
            .on_action(cx.listener(Self::on_turn_into))
            .on_action(cx.listener(Self::on_toggle_task))
            .on_action(cx.listener(Self::on_edit_link))
            .on_action(cx.listener(Self::on_move_block_up))
            .on_action(cx.listener(Self::on_move_block_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .child(page)
            .context_menu({
                let editor = cx.weak_entity();
                move |menu, _, cx| match editor.upgrade() {
                    Some(editor) => editor.update(cx, |this, cx| this.text_menu(menu, cx)),
                    None => menu,
                }
            });
        let typical = self.source.text().len() / self.lines.len().max(1);
        let heights = self.heights.element(&self.list, move || style::typical_height(typical));
        // A popup's keys are its own, so it is beside the text, not in it.
        div()
            .size_full()
            .relative()
            .child(text)
            .child(
                canvas(|_, _, _| {}, move |bounds, _, window, cx| after_paint(&editor, bounds, window, cx))
                    .absolute()
                    .inset_0(),
            )
            .child(heights)
            .child(edge_fades(&self.list, cx.theme().background))
            .vertical_scrollbar(&self.list)
            .children(self.render_popup(window, cx))
    }
}

/// Runs over the painted lines: connects the keyboard's input method, follows
/// a drag beyond the editor, and brings the caret into view.
fn after_paint(editor: &Entity<Editor>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let focus = editor.read(cx).focus.clone();
    window.handle_input(&focus, ElementInputHandler::new(bounds, editor.clone()), cx);

    if editor.read(cx).drag.is_some() {
        let dragged = Rc::new(editor.downgrade());
        let released = dragged.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.bubble() {
                let _ = dragged.update(cx, |editor, cx| editor.on_drag(event, window, cx));
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, _, window, cx| {
            let _ = released.update(cx, |editor, cx| editor.on_mouse_up(event, window, cx));
        });
    }
    editor.update(cx, |editor, cx| editor.finish_revealing(window, cx));
}

impl Editor {
    /// Scrolls the last bit once the caret's row has been laid out: a line can
    /// be taller than the page.
    fn finish_revealing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.reveal_caret) {
            return;
        }
        let Some(caret) = self.caret_bounds() else { return self.jump_to_caret(window, cx) };
        let viewport = self.list.viewport_bounds();
        let margin = px(12.);
        let distance = if caret.top() < viewport.top() + margin {
            caret.top() - viewport.top() - margin
        } else if caret.bottom() > viewport.bottom() - margin {
            caret.bottom() - viewport.bottom() + margin
        } else {
            return;
        };
        cx.on_next_frame(window, move |this, _, cx| {
            this.list.scroll_by(distance);
            cx.notify();
        });
    }
    /// Goes straight to the caret's line. How far away it is was only a guess if there are lines
    /// before it that were never drawn, and the guess was wrong.
    fn jump_to_caret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = self.line_of(self.core.sel.head.block) else { return };
        if self.list.logical_scroll_top().item_ix == line {
            return;
        }
        cx.on_next_frame(window, move |this, _, cx| {
            this.list.scroll_to(ListOffset { item_ix: line, offset_in_item: px(0.) });
            this.reveal_caret = true;
            cx.notify();
        });
    }
}
