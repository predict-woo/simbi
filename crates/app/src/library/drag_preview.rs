//! What follows the pointer while items are dragged: a card for each, spread like a hand of cards.

use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, Bounds, Context, Hsla, IntoElement, ParentElement as _, Path, PathBuilder, Pixels,
    Point, Render, SharedString, Styled as _, Window, canvas, div, ease_out_quint, point, px, rems,
};

/// More would only be a mess. A number says how many there really are.
const MOST_CARDS: usize = 3;

/// How far the free end of a card is above that of the one before it.
const SPREAD: Pixels = px(13.);

/// How long the cards take to spread once they are picked up.
const SPREAD_TIME: Duration = Duration::from_millis(250);

pub struct DragPreview {
    /// The item that was grabbed, on the card at the top.
    name: SharedString,
    count: usize,
    grabbed_at: Point<Pixels>,
}

impl DragPreview {
    pub fn new(name: SharedString, count: usize, grabbed_at: Point<Pixels>) -> Self {
        Self { name, count, grabbed_at }
    }
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let look = CardLook { fill: theme.popover, border: theme.border, radius: theme.radius };
        let hidden_cards = self.count.min(MOST_CARDS).saturating_sub(1);
        let spread = Animation::new(SPREAD_TIME).with_easing(ease_out_quint());
        let others = div().absolute().inset_0().with_animation("spread", spread, move |others, progress| {
            others.child(cards_behind(hidden_cards, SPREAD * progress, look))
        });
        let card = div()
            .relative()
            .px_3()
            .py_2()
            .rounded(look.radius)
            .border_1()
            .border_color(look.border)
            .bg(look.fill)
            .text_color(theme.popover_foreground)
            .text_sm()
            .truncate()
            .shadow_md()
            .child(self.name.clone());
        let count = div()
            .absolute()
            .top(rems(-0.5))
            .right(rems(-0.5))
            .px_1p5()
            .rounded_full()
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .text_xs()
            .child(self.count.to_string());
        div().pl(self.grabbed_at.x).pt(self.grabbed_at.y).child(
            div()
                .relative()
                .min_w(rems(7.))
                .max_w(rems(16.))
                .child(others)
                .child(card)
                .when(self.count > MOST_CARDS, |cards| cards.child(count)),
        )
    }
}

#[derive(Clone, Copy)]
struct CardLook {
    fill: Hsla,
    border: Hsla,
    radius: Pixels,
}

/// The cards under the one that is drawn over this: each is turned a bit further around the end
/// where a hand would hold them, and a bit darker than the one before.
fn cards_behind(count: usize, spread: Pixels, look: CardLook) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |card, (), window, _| {
            let held_at = card.bottom_left() + point(px(10.), px(4.));
            for place in (1..=count).rev() {
                let angle = -(spread * place as f32 / card.size.width).atan().to_degrees();
                let outline = |path| turned_card(path, card, look.radius, held_at, angle);
                // A card that can't be drawn is only missing from the decoration.
                if let (Ok(inside), Ok(border)) = (outline(PathBuilder::fill()), outline(PathBuilder::stroke(px(1.)))) {
                    window.paint_path(inside, look.fill.blend(look.border.opacity(0.2 * place as f32)));
                    window.paint_path(border, look.border);
                }
            }
        },
    )
    .size_full()
}

/// The outline of `card`, turned clockwise by `angle` degrees around `pivot`.
fn turned_card(
    mut path: PathBuilder,
    card: Bounds<Pixels>,
    radius: Pixels,
    pivot: Point<Pixels>,
    angle: f32,
) -> anyhow::Result<Path> {
    // The path turns around its origin, so that is where the pivot has to be at first.
    let (left, top) = (card.left() - pivot.x, card.top() - pivot.y);
    let (right, bottom) = (left + card.size.width, top + card.size.height);
    let corner = point(radius, radius);
    path.move_to(point(left + radius, top));
    path.line_to(point(right - radius, top));
    path.arc_to(corner, px(0.), false, true, point(right, top + radius));
    path.line_to(point(right, bottom - radius));
    path.arc_to(corner, px(0.), false, true, point(right - radius, bottom));
    path.line_to(point(left + radius, bottom));
    path.arc_to(corner, px(0.), false, true, point(left, bottom - radius));
    path.line_to(point(left, top + radius));
    path.arc_to(corner, px(0.), false, true, point(left + radius, top));
    path.close();
    path.rotate(angle);
    path.translate(pivot);
    path.build()
}
