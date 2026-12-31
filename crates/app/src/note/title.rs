//! The note's title, which is the name of its folder.

use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, rems,
};

/// The title as a line of text the user can change. It takes effect once they leave it.
pub struct TitleField {
    /// The title the note has.
    title: SharedString,
    input: Entity<InputState>,
    _subscription: Subscription,
}

pub enum TitleEvent {
    /// The user entered another title.
    Entered(SharedString),
    /// The user is done here, and goes on to write.
    Left,
}

impl EventEmitter<TitleEvent> for TitleField {}

impl TitleField {
    pub fn new(title: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Title").default_value(title.clone()));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.commit(window, cx);
                cx.emit(TitleEvent::Left);
            }
            InputEvent::Blur => this.commit(window, cx),
            InputEvent::Change | InputEvent::Focus => {}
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

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entered = self.input.read(cx).value();
        // It shows the note's real title until that has changed, which can fail.
        self.reset(window, cx);
        if entered != self.title {
            cx.emit(TitleEvent::Entered(entered));
        }
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_value(self.title.clone(), window, cx));
    }
}

impl Render for TitleField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                this.reset(window, cx);
                cx.emit(TitleEvent::Left);
            }))
            .child(
                Input::new(&self.input)
                    .appearance(false)
                    .aria_label("Title")
                    .px_0()
                    .h(rems(2.5))
                    .text_3xl()
                    .line_height(rems(2.25))
                    .font_weight(FontWeight::BOLD),
            )
    }
}
