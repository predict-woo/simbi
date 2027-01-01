//! The note's title, which is the name of its folder.

use gpui_kit::component::input::{Escape, InputEvent, Textarea, TextareaState};
use gpui_kit::component::{Sizable as _, Size};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, relative,
};

/// How far a long title grows before it scrolls.
const MAX_LINES: usize = 4;

/// The title as text the user can change, on as many lines as it needs. It takes effect once
/// they leave it. What they have typed until then is reported, for when the whole note goes.
pub struct TitleField {
    /// The title the note has.
    title: SharedString,
    input: Entity<TextareaState>,
    _subscription: Subscription,
}

pub enum TitleEvent {
    /// The user is typing this title, or `None` once they entered it or gave it up.
    Typed(Option<SharedString>),
    /// The user entered another title.
    Entered(SharedString),
    /// The user is done here, and goes on to write.
    Left,
}

impl EventEmitter<TitleEvent> for TitleField {}

impl TitleField {
    pub fn new(title: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, MAX_LINES)
                .submit_on_enter(true)
                .placeholder("Title")
                .default_value(title.clone())
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.commit(window, cx);
                cx.emit(TitleEvent::Left);
            }
            // It also comes when another app is brought to the front. The title keeps the
            // focus then, and the user goes on typing when they are back.
            InputEvent::Blur if !input.focus_handle(cx).is_focused(window) => this.commit(window, cx),
            InputEvent::Change => {
                let typed = Some(this.typed(cx)).filter(|typed| *typed != this.title);
                cx.emit(TitleEvent::Typed(typed));
            }
            InputEvent::Blur | InputEvent::Focus => {}
        });
        Self { title, input, _subscription: subscription }
    }

    /// The note is called `title` now. What the user is just typing stays.
    pub fn set_title(&mut self, title: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let is_untouched = self.input.read(cx).value() == self.title;
        self.title = title;
        if is_untouched {
            self.reset(window, cx);
        }
    }

    /// Puts the cursor into the title with everything selected, for typing another one.
    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    fn typed(&self, cx: &App) -> SharedString {
        single_line(&self.input.read(cx).value())
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entered = self.typed(cx);
        // It shows the note's real title until that has changed, which can fail.
        self.reset(window, cx);
        if entered != self.title {
            cx.emit(TitleEvent::Entered(entered));
        }
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_value(self.title.clone(), window, cx));
        cx.emit(TitleEvent::Typed(None));
    }
}

impl Render for TitleField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The field keeps a distance between its edge and its text, which has to line up with
        // everything below.
        let inset = Size::XSmall;
        div()
            .mx(-inset.input_px())
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                this.reset(window, cx);
                cx.emit(TitleEvent::Left);
            }))
            .child(
                Textarea::new(&self.input)
                    .appearance(false)
                    .aria_label("Title")
                    .with_size(inset)
                    .p_0()
                    .text_3xl()
                    .line_height(relative(1.2))
                    .font_weight(FontWeight::BOLD),
            )
    }
}

/// A title is the name of a folder, so line breaks that were typed or pasted become spaces.
fn single_line(text: &str) -> SharedString {
    text.split_whitespace().collect::<Vec<_>>().join(" ").into()
}
