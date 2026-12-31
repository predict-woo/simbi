//! The form that adds a link to the selected text or changes one.

use fdl_core::{
    editor::core::{Pos, Selection},
    model::Marks,
};
use gpui_kit::{
    assets::IconName,
    component::{
        Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Escape, Input, InputEvent, InputState},
    },
    prelude::*,
    *,
};

use super::Editor;
use crate::{actions::EditLink, links::LinkTarget};

/// The link is on the selected text.
pub(super) struct LinkForm {
    input: Entity<InputState>,
    /// There is a link already, which can be opened and removed.
    exists: bool,
    _subscription: Subscription,
}

impl Editor {
    pub(super) fn on_edit_link(&mut self, _: &EditLink, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let existing = self.link_at_caret();
        let exists = existing.is_some();
        let url = match existing {
            Some((text, url)) => {
                self.core.sel = text;
                url
            }
            None if !self.core.sel.is_collapsed() => String::new(),
            None => return,
        };
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Paste a link");
            input.set_value(url, window, cx);
            input
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                let url = input.read(cx).value().trim().to_owned();
                this.apply_link((!url.is_empty()).then(|| with_scheme(url)), window, cx);
            }
            InputEvent::Blur => {
                this.link_form = None;
                cx.notify();
            }
            _ => {}
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.link_form = Some(LinkForm { input, exists, _subscription: subscription });
        cx.notify();
    }

    fn apply_link(&mut self, url: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_link_form(window, cx);
        self.edit(cx, |core| {
            core.apply_marks(|marks: &mut Marks| marks.link = url.clone());
            core.sel = Selection::caret(core.ordered().1);
        });
    }

    fn close_link_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.link_form = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The URL link the caret is in or at the edge of, with the text it is on.
    fn link_at_caret(&self) -> Option<(Selection, String)> {
        let Pos { block, offset } = self.core.sel.head;
        let text = self.core.text_of(block)?;
        let (range, url) = text.spans().find_map(|(range, marks)| {
            let link = marks.link.as_ref().filter(|link| matches!(LinkTarget::parse(link), LinkTarget::Url(_)))?;
            (range.start <= offset && offset <= range.end).then(|| (range, link.clone()))
        })?;
        Some((Selection { anchor: Pos::new(block, range.start), head: Pos::new(block, range.end) }, url))
    }

    pub(super) fn render_link_form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.link_form.as_ref()?;
        let url = form.input.read(cx).value();
        let row = h_flex()
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.close_link_form(window, cx)))
            .w(px(340.))
            .gap_1()
            // A press in the form is not one in the text behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Input::new(&form.input).small().appearance(false).flex_1())
            .when(form.exists, |row| {
                row.child(
                    Button::new("open-link")
                        .ghost()
                        .small()
                        .icon(IconName::ExternalLink)
                        .tooltip("Open link")
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
                .child(
                    Button::new("remove-link")
                        .ghost()
                        .small()
                        .icon(IconName::Unlink)
                        .tooltip("Remove link")
                        .on_click(cx.listener(|this, _, window, cx| this.apply_link(None, window, cx))),
                )
            });
        Some(row.into_any_element())
    }
}

/// A typed address without a scheme is one on the web.
fn with_scheme(url: String) -> String {
    let has_scheme = url.contains("://") || url.starts_with("mailto:") || url.starts_with(['/', '.', '#']);
    if has_scheme { url } else { format!("https://{url}") }
}

#[cfg(test)]
mod tests {
    use super::with_scheme;

    #[test]
    fn a_bare_domain_becomes_a_web_address() {
        assert_eq!(with_scheme("getsimbi.app".into()), "https://getsimbi.app");
        for kept in ["http://a.b", "mailto:a@b.c", "./notes.md", "#part"] {
            assert_eq!(with_scheme(kept.into()), kept);
        }
    }
}
