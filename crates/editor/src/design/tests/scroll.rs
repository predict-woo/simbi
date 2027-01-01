//! A scroll bar under the pointer, over a box 220 × 160 of 30 rows 24 tall.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, InteractiveElement as _, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, Render, ScrollDelta, ScrollEvent, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, VisualTestContext, Window, canvas, div, point, px,
};

use super::window_view;
use crate::design::scroll;

struct ScrollHost(ScrollHandle, Rc<Cell<Option<Bounds<Pixels>>>>);
impl Render for ScrollHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let at = self.1.clone();
        div().size_full().child(
            div().absolute().top(px(40.)).left(px(40.)).child(
                div()
                    .id("contract-scroll")
                    .relative()
                    .w(px(220.))
                    .h(px(160.))
                    .overflow_y_scroll()
                    .track_scroll(&self.0)
                    .flex()
                    .flex_col()
                    .children((0..30usize).map(|i| div().flex_none().h(px(24.)).child(format!("row {i}"))))
                    .child(
                        canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {})
                            .absolute()
                            .top_0()
                            .left_0()
                            .w(px(220.))
                            .h(px(160.)),
                    )
                    .child(scroll::bar("contract-scroll", &self.0, 0.)),
            ),
        )
    }
}

struct Scrolled {
    cx: VisualTestContext,
    handle: ScrollHandle,
    at: Rc<Cell<Option<Bounds<Pixels>>>>,
}
impl Scrolled {
    fn frame(&mut self) {
        self.cx.executor().advance_clock(std::time::Duration::from_millis(16));
        self.cx.run_until_parked();
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn open(cx: &mut TestAppContext) -> Self {
        let (handle, at) = (ScrollHandle::new(), Rc::new(Cell::new(None)));
        let (_, vcx) = {
            let (h, a) = (handle.clone(), at.clone());
            window_view(cx, move |_, _| ScrollHost(h, a))
        };
        let mut s = Scrolled { cx: vcx.clone(), handle, at };
        s.frame();
        s.frame();
        s
    }
    fn area(&mut self) -> Bounds<Pixels> {
        self.at.get().expect("the box is drawn")
    }
    fn move_to(&mut self, p: Point<Pixels>) {
        self.cx.simulate_mouse_move(p, None, Modifiers::default());
        self.frame();
        self.frame();
    }
    fn down(&mut self, p: Point<Pixels>) {
        self.cx.simulate_event(MouseDownEvent {
            position: p,
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        });
        self.frame();
    }
    fn drag_to(&mut self, p: Point<Pixels>) {
        self.cx.simulate_mouse_move(p, Some(MouseButton::Left), Modifiers::default());
        self.frame();
    }
    fn up(&mut self, p: Point<Pixels>) {
        self.cx.simulate_event(MouseUpEvent {
            position: p,
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 1,
        });
        self.frame();
    }
    fn wheel(&mut self, p: Point<Pixels>, dy: f32) {
        self.cx.simulate_event(ScrollEvent {
            position: p,
            delta: ScrollDelta::Pixels(point(px(0.), px(-dy))),
            ..Default::default()
        });
        self.frame();
    }
    fn scrolled(&mut self) -> f32 {
        -f32::from(self.handle.offset().y)
    }
}

/// A press on the track, below the thumb, scrolls there at once — before the pointer moves.
#[gpui::test]
fn a_press_on_the_track_scrolls_there_at_once(cx: &mut TestAppContext) {
    let mut s = Scrolled::open(cx);
    let a = s.area();
    let p = point(a.right() - px(5.), a.bottom() - px(12.));
    s.move_to(p);
    assert_eq!(s.scrolled(), 0.);
    s.down(p);
    assert!(s.scrolled() > 200., "the press itself scrolls towards the end: {}", s.scrolled());
}

/// The thumb follows the pointer that holds it, from where it was taken (30 rows of 24 in a box 160
/// tall: the thumb about 35 of its 158), back to the top and no further; let go, the pointer moves alone.
#[gpui::test]
fn a_held_thumb_follows_the_pointer(cx: &mut TestAppContext) {
    let mut s = Scrolled::open(cx);
    let a = s.area();
    let p = point(a.right() - px(5.), a.top() + px(10.));
    s.move_to(p);
    s.down(p);
    assert_eq!(s.scrolled(), 0., "a press on the thumb doesn't move it");
    s.drag_to(p + point(px(0.), px(40.)));
    let down = s.scrolled();
    // the content moves as far beyond the thumb as the content is longer than the track
    assert!(down > 150. && down < 220., "held, the thumb follows: {down}");
    s.drag_to(p - point(px(0.), px(30.)));
    assert_eq!(s.scrolled(), 0., "back past the top: at the top");
    s.drag_to(p + point(px(0.), px(20.)));
    s.up(p + point(px(0.), px(20.)));
    let at = s.scrolled();
    s.move_to(p + point(px(0.), px(80.)));
    assert_eq!(s.scrolled(), at, "let go, the pointer moves alone");
}

/// After a press on the track the thumb, centred under the pointer, follows it until the button
/// goes up (6ca9e962: the press, then the pointer, as one gesture).
#[gpui::test]
fn after_a_press_on_the_track_the_thumb_follows(cx: &mut TestAppContext) {
    let mut s = Scrolled::open(cx);
    let a = s.area();
    let p = point(a.right() - px(5.), a.bottom() - px(12.));
    s.move_to(p);
    s.down(p);
    let end = s.scrolled();
    s.drag_to(point(p.x, a.top() + px(80.)));
    let mid = s.scrolled();
    assert!(mid < end - 100. && mid > 100., "it follows the pointer up: {end} → {mid}");
    s.up(point(p.x, a.top() + px(80.)));
}

/// The wheel over the bar scrolls the box: the bar takes presses, not the wheel.
#[gpui::test]
fn the_wheel_over_the_bar_scrolls(cx: &mut TestAppContext) {
    let mut s = Scrolled::open(cx);
    let a = s.area();
    let p = point(a.right() - px(5.), a.top() + px(80.));
    s.move_to(p);
    s.wheel(p, 60.);
    assert!(s.scrolled() > 30., "the wheel over the bar scrolls: {}", s.scrolled());
}
