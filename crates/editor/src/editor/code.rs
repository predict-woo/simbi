//! Code blocks.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

use fdl_core::model::{BlockId, BlockKind};
use gpui_kit::{
    component::{ActiveTheme as _, clipboard::Clipboard, h_flex},
    prelude::*,
    *,
};

use super::Editor;
use crate::{highlight, outline::Role, style, text::StyledText};

type Names = Rc<Vec<(Range<usize>, &'static str)>>;

/// What the grammars found in each block, until its code changes.
#[derive(Default)]
pub(super) struct HighlightCache(RefCell<HashMap<BlockId, (String, SharedString, Names)>>);

impl HighlightCache {
    fn names(&self, id: BlockId, language: &str, code: &SharedString) -> Names {
        let mut cache = self.0.borrow_mut();
        if let Some((_, _, names)) = cache.get(&id).filter(|(lang, text, _)| lang == language && text == code) {
            return names.clone();
        }
        let names = Rc::new(highlight::names(language, code));
        cache.insert(id, (language.to_owned(), code.clone(), names.clone()));
        names
    }
}

impl Editor {
    pub(super) fn render_code(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(BlockKind::Code { lang, raw, .. }) = self.core.kind_of(id) else {
            return Empty.into_any_element();
        };
        let language: SharedString = lang.clone().into();
        let (is_html, code) = (*raw, SharedString::from(self.text_of(id).to_owned()));
        let names = self.highlights.names(id, &language, &code);
        let mut style = style::text_style(&Role::Code, cx);
        if is_html {
            style.color = cx.theme().muted_foreground;
        }
        let text = StyledText::code(code.clone(), &highlight::styles(&names, cx), &style);
        let theme = cx.theme();
        let corner = h_flex()
            .absolute()
            .top_1p5()
            .right_1p5()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(language)
            .child(
                div()
                    .invisible()
                    .group_hover("code", |copy| copy.visible())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(Clipboard::new(("copy-code", id.0)).value(code)),
            );
        div()
            .group("code")
            .relative()
            .w_full()
            .px_4()
            .py_3()
            .rounded(theme.radius_lg)
            .bg(theme.muted.opacity(0.6))
            .child(self.text_element(id, text, style, window, cx))
            .child(corner)
            .into_any_element()
    }
}
