//! The one-line form for what lies behind the text: a link's address, or an
//! equation's source.

use fdl_core::{
    editor::core::{Core, Pos, Selection},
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

/// The length of the character an equation is in the text.
const OBJECT_LEN: usize = '\u{fffc}'.len_utf8();

/// An open form. What it is about is selected in the text.
pub(super) struct Form {
    input: Entity<InputState>,
    subject: Subject,
    _subscription: Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Subject {
    /// The selected text's address. One that exists can be opened and removed.
    Link { exists: bool },
    /// The selected equation's source.
    Equation,
}

impl Editor {
    pub(super) fn on_edit_link(&mut self, _: &EditLink, window: &mut Window, cx: &mut Context<Self>) {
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
        self.open_form(Subject::Link { exists }, url, window, cx);
    }

    /// Opens the source of the equation at `pos`. False if there is none.
    pub(super) fn edit_equation(&mut self, pos: Pos, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(source) = self.core.equation_source(pos) else { return false };
        let end = Pos::new(pos.block, pos.offset + OBJECT_LEN);
        self.core.sel = Selection { anchor: pos, head: end };
        self.open_form(Subject::Equation, source.trim().to_owned(), window, cx);
        true
    }

    fn open_form(&mut self, subject: Subject, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder(match subject {
                Subject::Link { .. } => "Paste a link",
                Subject::Equation => "LaTeX, such as E = mc^2",
            });
            input.set_value(text, window, cx);
            input
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                let text = input.read(cx).value().trim().to_owned();
                this.submit_form(text, window, cx);
            }
            // Whoever fetches an address from another app comes back to the form.
            InputEvent::Blur if window.is_window_active() => {
                this.form = None;
                cx.notify();
            }
            _ => {}
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.form = Some(Form { input, subject, _subscription: subscription });
        cx.notify();
    }

    /// Applies what was entered. Nothing removes the link or the equation.
    fn submit_form(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(subject) = self.form.as_ref().map(|form| form.subject) else { return };
        self.close_form(window, cx);
        match subject {
            Subject::Link { .. } => {
                let url = (!text.is_empty()).then(|| with_scheme(text));
                self.edit(cx, |core| {
                    core.apply_marks(|marks: &mut Marks| marks.link = url.clone());
                    core.sel = Selection::caret(core.ordered().1);
                });
            }
            Subject::Equation if text.is_empty() => self.edit(cx, Core::delete_selection),
            Subject::Equation => self.edit(cx, |core| {
                let (start, end) = core.ordered();
                core.set_equation_source(start, &text);
                core.sel = Selection::caret(end);
            }),
        }
    }

    fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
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

    pub(super) fn render_form(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.form.as_ref()?;
        let row = h_flex()
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.close_form(window, cx)))
            .w(px(340.))
            .gap_1()
            // A press in the form is not one in the text behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Input::new(&form.input).small().appearance(false).flex_1());
        let button = |id: &'static str, icon: IconName, tooltip: &'static str| {
            Button::new(id).ghost().small().icon(icon).tooltip(tooltip)
        };
        let remove = |id, tooltip| {
            button(id, IconName::Trash, tooltip)
                .on_click(cx.listener(|this, _, window, cx| this.submit_form(String::new(), window, cx)))
        };
        let row = match form.subject {
            Subject::Link { exists: false } => row,
            Subject::Link { exists: true } => {
                let url = form.input.read(cx).value();
                let open = button("open-link", IconName::ExternalLink, "Open link");
                row.child(open.on_click(move |_, _, cx| cx.open_url(&url))).child(remove("remove-link", "Remove link"))
            }
            Subject::Equation => row.child(remove("remove-equation", "Remove equation")),
        };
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
