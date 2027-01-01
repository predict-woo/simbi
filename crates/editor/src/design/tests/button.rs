//! A button, enabled and not.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, Entity, IntoElement, Modifiers, ParentElement as _, Pixels, Point, Render, Styled as _,
    TestAppContext, VisualTestContext, Window, canvas, div, px, size,
};

use super::{frames, window_view};
use crate::design::tooltip::{TIP_AT, TipExt as _};

struct ButtonHost {
    disabled: bool,
    clicks: usize,
    at: Rc<Cell<Option<Bounds<Pixels>>>>,
}
impl Render for ButtonHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let at = self.at.clone();
        let button = crate::design::Button::ghost("contract-button")
            .icon("undo")
            .disabled(self.disabled)
            .on_click(cx.listener(|h: &mut Self, _, _, cx| {
                h.clicks += 1;
                cx.notify();
            }))
            .tip("Undo", None);
        div().size_full().child(
            div()
                .absolute()
                .top(px(40.))
                .left(px(40.))
                .child(button)
                .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0()),
        )
    }
}

struct Pressed {
    cx: VisualTestContext,
    host: Entity<ButtonHost>,
}
impl Pressed {
    fn open(cx: &mut TestAppContext, disabled: bool) -> Self {
        let (host, vcx) = window_view(cx, move |_, _| ButtonHost { disabled, clicks: 0, at: Default::default() });
        let vcx = vcx.clone();
        vcx.simulate_resize(size(px(600.), px(400.)));
        vcx.run_until_parked();
        let mut b = Pressed { cx: vcx, host };
        b.rest(16);
        b
    }
    fn bounds(&mut self) -> Bounds<Pixels> {
        let host = self.host.clone();
        self.cx.update(|_, cx| host.read(cx).at.get()).expect("the button is drawn")
    }
    fn move_to(&mut self, p: Point<Pixels>) {
        self.cx.simulate_mouse_move(p, None, Modifiers::default());
        self.cx.run_until_parked();
    }
    fn click(&mut self, p: Point<Pixels>) {
        self.cx.simulate_click(p, Modifiers::default());
        self.cx.run_until_parked();
    }
    fn rest(&mut self, ms: u64) {
        frames(&mut self.cx, ms)
    }
    fn clicks(&mut self) -> usize {
        let host = self.host.clone();
        self.cx.update(|_, cx| host.read(cx).clicks)
    }
    fn shown(&mut self) -> bool {
        TIP_AT.set(None);
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        TIP_AT.get().is_some()
    }
}

/// A disabled button takes no click and shows no
/// tooltip; the same button enabled does both.
#[gpui::test]
fn a_disabled_button_takes_no_click_and_shows_no_tooltip(cx: &mut TestAppContext) {
    for disabled in [true, false] {
        let mut b = Pressed::open(cx, disabled);
        let at = b.bounds().center();
        b.move_to(at);
        b.rest(1500);
        assert_eq!(b.shown(), !disabled, "disabled: {disabled}: a tooltip after resting on it");
        b.click(at);
        assert_eq!(b.clicks(), usize::from(!disabled), "disabled: {disabled}: clicks taken");
    }
}
