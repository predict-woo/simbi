//! The mouse and the trackpad over the terminal.

use std::time::Duration;

use gpui_kit::{
    Context, CursorStyle, DispatchPhase, Entity, Hitbox, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, Task, Window, point,
};
use libghostty_vt::{
    key::Key,
    mouse::{Action, Button},
};

use super::{TerminalEvent, TerminalView};
use crate::{
    keys::KeyInput,
    links::Link,
    mouse::{self, MouseReport, WheelSteps, wheel_buttons},
    screen::PointerPosition,
    scrollbar::Scrollbar,
};

/// How often a selection dragged past the edge scrolls by a line.
const AUTOSCROLL_INTERVAL: Duration = Duration::from_millis(30);

#[derive(Default)]
pub(super) struct Pointer {
    wheel: WheelSteps,
    drag: Option<Drag>,
    /// The link that a click would open, while the Command key is held over one.
    pub link: Option<Link>,
    is_near_scrollbar: bool,
}

/// What the mouse button that is held down started.
enum Drag {
    /// A selection, which scrolls by itself while the pointer is above or below the terminal.
    Selection { pointer: PointerPosition, rectangle: bool, autoscroll: Option<Task<()>> },
    /// Something in the program, which is told about every move.
    Program(Button),
    /// The scrollbar, held this far below the top of its thumb.
    Scrollbar { grip: Pixels },
}

/// Listens to the whole window, because a drag goes on outside the terminal.
pub(super) fn listen(view: &Entity<TerminalView>, hitbox: &Hitbox, window: &mut Window) {
    let (terminal, area) = (view.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && area.is_hovered(window) {
            terminal.update(cx, |view, cx| view.mouse_down(event, cx));
        }
    });
    let (terminal, area) = (view.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble {
            let is_hovered = area.is_hovered(window);
            terminal.update(cx, |view, cx| view.mouse_moved(event, is_hovered, cx));
        }
    });
    let terminal = view.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble {
            terminal.update(cx, |view, cx| view.mouse_up(event, cx));
        }
    });
    let (terminal, area) = (view.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && area.should_handle_scroll(window) {
            terminal.update(cx, |view, cx| view.scrolled(event, cx));
        }
    });
}

impl TerminalView {
    /// `None` before the terminal is laid out, when nothing can point at it either.
    fn pointer_position(&self, position: Point<Pixels>) -> Option<PointerPosition> {
        let metrics = self.metrics?;
        let position = position - self.area.origin;
        let device = |offset: Pixels| f64::from((offset * metrics.scale).as_f32());
        let cell = metrics.cell_at(position, self.screen.size());
        Some(PointerPosition { x: device(position.x), y: device(position.y), cell })
    }

    /// Programs that use the mouse get it, unless Shift is held to select text anyway.
    fn program_has_mouse(&self, modifiers: Modifiers) -> bool {
        self.screen.tracks_mouse() && !modifiers.shift && self.exit_status.is_none()
    }

    fn report_mouse(&mut self, report: &MouseReport) {
        self.pty.write(self.screen.encode_mouse(report));
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(pointer) = self.pointer_position(event.position) else { return };
        let modifiers = event.modifiers;
        if event.button == MouseButton::Left {
            if let Some(scrollbar) = self.scrollbar().filter(|scrollbar| scrollbar.reaches(event.position)) {
                self.grab_scrollbar(scrollbar, event.position.y, cx);
                return;
            }
            if modifiers.platform
                && let Some(link) = self.screen.link_at(pointer.cell)
            {
                cx.emit(TerminalEvent::LinkClicked(link.address.into()));
                return;
            }
        }
        if self.program_has_mouse(modifiers) {
            if let Some(button) = mouse::button(event.button) {
                self.pointer.drag = Some(Drag::Program(button));
                self.report_mouse(&MouseReport { action: Action::Press, button: Some(button), modifiers, pointer });
            }
        } else if event.button == MouseButton::Left {
            self.screen.press(pointer, event.click_count);
            self.pointer.drag = Some(Drag::Selection { pointer, rectangle: modifiers.alt, autoscroll: None });
            cx.notify();
        }
    }

    fn mouse_moved(&mut self, event: &MouseMoveEvent, is_hovered: bool, cx: &mut Context<Self>) {
        let Some(moved) = self.pointer_position(event.position) else { return };
        let modifiers = event.modifiers;
        match &mut self.pointer.drag {
            Some(Drag::Selection { pointer, rectangle, .. }) => {
                (*pointer, *rectangle) = (moved, modifiers.alt);
                self.screen.drag(moved, modifiers.alt);
                self.autoscroll_selection(cx);
                cx.notify();
            }
            &mut Some(Drag::Program(button)) => {
                self.report_mouse(&MouseReport {
                    action: Action::Motion,
                    button: Some(button),
                    modifiers,
                    pointer: moved,
                });
            }
            &mut Some(Drag::Scrollbar { grip }) => {
                if let Some(scrollbar) = self.scrollbar() {
                    self.screen.scroll_to_row(scrollbar.row_at(event.position.y - grip));
                    cx.notify();
                }
            }
            None => {
                if is_hovered && self.program_has_mouse(modifiers) {
                    self.report_mouse(&MouseReport { action: Action::Motion, button: None, modifiers, pointer: moved });
                }
                let is_near_scrollbar =
                    is_hovered && self.scrollbar().is_some_and(|scrollbar| scrollbar.reaches(event.position));
                // Links are only looked for, and the scrollbar only shown, when the terminal is drawn.
                if modifiers.platform || self.pointer.is_near_scrollbar != is_near_scrollbar {
                    self.pointer.is_near_scrollbar = is_near_scrollbar;
                    cx.notify();
                }
            }
        }
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(pointer) = self.pointer_position(event.position) else { return };
        let pressed = match &self.pointer.drag {
            Some(Drag::Program(button)) => *button,
            Some(Drag::Selection { .. } | Drag::Scrollbar { .. }) => Button::Left,
            None => return,
        };
        // Another button may be let go while the one that started the drag is still down.
        if mouse::button(event.button) != Some(pressed) {
            return;
        }
        match self.pointer.drag.take() {
            Some(Drag::Program(_)) => {
                let modifiers = event.modifiers;
                self.report_mouse(&MouseReport { action: Action::Release, button: Some(pressed), modifiers, pointer });
            }
            Some(Drag::Selection { .. }) => self.screen.release(pointer),
            Some(Drag::Scrollbar { .. }) | None => {}
        }
        cx.notify();
    }

    fn grab_scrollbar(&mut self, scrollbar: Scrollbar, y: Pixels, cx: &mut Context<Self>) {
        let thumb = scrollbar.thumb();
        // A click above or below the thumb brings the middle of the thumb there.
        let grip = if (thumb.top()..thumb.bottom()).contains(&y) { y - thumb.top() } else { thumb.size.height / 2. };
        self.screen.scroll_to_row(scrollbar.row_at(y - grip));
        self.pointer.drag = Some(Drag::Scrollbar { grip });
        cx.notify();
    }

    /// Scrolls for as long as a selection is held past the top or bottom, whether or not the pointer moves.
    fn autoscroll_selection(&mut self, cx: &mut Context<Self>) {
        let Some(Drag::Selection { autoscroll, .. }) = &mut self.pointer.drag else { return };
        if autoscroll.is_some() {
            return;
        }
        *autoscroll = Some(cx.spawn(async move |view, cx| {
            while view.update(cx, Self::autoscroll_step).unwrap_or(false) {
                cx.background_executor().timer(AUTOSCROLL_INTERVAL).await;
            }
        }));
    }

    fn autoscroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(Drag::Selection { pointer, rectangle, autoscroll }) = &mut self.pointer.drag else { return false };
        let has_scrolled = self.screen.autoscroll(*pointer, *rectangle);
        if has_scrolled {
            cx.notify();
        } else {
            *autoscroll = None;
        }
        has_scrolled
    }

    fn scrolled(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let (Some(metrics), Some(pointer)) = (self.metrics, self.pointer_position(event.position)) else { return };
        cx.stop_propagation();
        let steps = self.pointer.wheel.advance(event.delta, event.touch_phase, metrics.cell);
        if steps == point(0, 0) {
            return;
        }
        let modifiers = event.modifiers;
        if self.program_has_mouse(modifiers) {
            for button in wheel_buttons(steps) {
                self.report_mouse(&MouseReport { action: Action::Press, button: Some(button), modifiers, pointer });
            }
        } else if self.screen.scrolls_with_arrow_keys() {
            let key = KeyInput::plain(if steps.y > 0 { Key::ArrowUp } else { Key::ArrowDown });
            let bytes = self.screen.encode_key(&key, self.option_key);
            self.pty.write(bytes.repeat(steps.y.unsigned_abs() as usize));
        } else {
            self.screen.scroll(steps.y);
            cx.notify();
        }
    }

    pub(super) fn modifiers_changed(&mut self, event: &ModifiersChangedEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.modifiers.platform || self.pointer.link.is_some() {
            cx.notify();
        }
    }

    /// The link to underline: the one under the pointer while the Command key is held.
    pub(super) fn link_under_pointer(&self, window: &Window) -> Option<Link> {
        let position = window.mouse_position();
        if !window.modifiers().platform || self.pointer.drag.is_some() || !self.area.contains(&position) {
            return None;
        }
        self.screen.link_at(self.pointer_position(position)?.cell)
    }

    pub(super) fn pointer_style(&self, window: &Window) -> CursorStyle {
        if self.pointer.link.is_some() {
            CursorStyle::PointingHand
        } else if self.pointer.is_near_scrollbar || self.program_has_mouse(window.modifiers()) {
            CursorStyle::Arrow
        } else {
            CursorStyle::IBeam
        }
    }

    /// The scrollbar while it has something to say: the view is scrolled up, or the pointer is there to use it.
    pub(super) fn visible_scrollbar(&self) -> Option<Scrollbar> {
        let is_used = self.pointer.is_near_scrollbar || matches!(self.pointer.drag, Some(Drag::Scrollbar { .. }));
        self.scrollbar().filter(|scrollbar| is_used || scrollbar.is_scrolled_up())
    }
}
