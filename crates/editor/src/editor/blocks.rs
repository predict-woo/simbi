//! How each kind of line looks.

use fdl_core::model::{Align, BlockId, BlockKind, RichText};
use gpui_kit::{
    assets::IconName,
    component::{ActiveTheme as _, Disableable as _, Icon, checkbox::Checkbox, h_flex},
    prelude::*,
    *,
};

use super::Editor;
use crate::{
    links::LinkTarget,
    outline::{Callout, Line, Role},
    source::variable_ranges,
    style::{self, INDENT},
    text::{Caret, RichTextElement, StyledText, TextStyle},
};

impl Editor {
    pub(super) fn render_line(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let lines = self.lines.clone();
        let Some(line) = lines.get(index) else { return Empty.into_any_element() };
        let above = index.checked_sub(1).map(|above| &lines[above]);
        let is_last = index + 1 == lines.len();
        let framed = self.render_framed(line, above, window, cx);
        let column = div().w_full().max_w(style::COLUMN_WIDTH).child(framed);
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(style::PAGE_INSET)
            .when(is_last, |row| row.pb(style::PAGE_BOTTOM))
            .child(column)
            .into_any_element()
    }

    /// A line inside the bars and boxes of the quotes and callouts it is in.
    /// Those join up with the ones of the line above if they are the same.
    pub(super) fn render_framed(
        &mut self,
        line: &Line,
        above: Option<&Line>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let gap = style::gap(above.map(|above| &above.role), &line.role);
        let joined = above.is_some_and(|above| line.continues_frame(above));
        let (outside, inside) = if joined { (px(0.), gap) } else { (gap, px(0.)) };
        let content = div().pt(inside).pl(INDENT * line.indent).child(self.render_block(line, window, cx));
        let mut framed = content.into_any_element();
        for _ in 0..line.quotes {
            framed = div()
                .pl(style::QUOTE_INDENT)
                .border_l_2()
                .border_color(cx.theme().border)
                .child(framed)
                .into_any_element();
        }
        if let Some(callout) = &line.callout {
            framed = self.render_callout(callout, framed, cx);
        }
        div().pt(outside).child(framed).into_any_element()
    }

    fn render_callout(&self, callout: &Callout, content: AnyElement, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let emoji = match self.core.kind_of(callout.id) {
            Some(BlockKind::Callout { emoji, .. }) if !emoji.is_empty() => emoji.clone(),
            _ => "💡".to_owned(),
        };
        div()
            .relative()
            .pl(px(40.))
            .pr_3()
            .bg(theme.muted)
            .when(callout.first, |part| {
                let emoji = div().absolute().left_3().top_3().child(emoji);
                part.pt_3().rounded_t(theme.radius_lg).child(emoji)
            })
            .when(callout.last, |part| part.pb_3().rounded_b(theme.radius_lg))
            .child(content)
            .into_any_element()
    }

    fn render_block(&mut self, line: &Line, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = line.id;
        match &line.role {
            Role::Paragraph | Role::Heading(_) | Role::TableHeader => self.render_text(id, &line.role, window, cx),
            Role::Bullet { .. } | Role::Numbered(_) | Role::Task { .. } => {
                let text = self.render_text(id, &line.role, window, cx);
                let marker = self.render_marker(id, &line.role, cx);
                h_flex().items_start().child(marker).child(div().flex_1().min_w_0().child(text)).into_any_element()
            }
            Role::Code => self.render_code(id, window, cx),
            Role::TableRow { row, is_last } => self.render_table_row(id, *row, *is_last, window, cx),
            Role::Image => self.render_image(id, cx),
            Role::Divider => {
                let rule = div().h(px(1.)).w_full().bg(cx.theme().border);
                self.atomic(id, div().py_2().child(rule), cx)
            }
            Role::Other => {
                let label = h_flex()
                    .gap_2()
                    .p_3()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().muted)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(Icon::new(IconName::FileCode))
                    .child("This part of the file can't be shown here. It is kept as it is.");
                self.atomic(id, label, cx)
            }
        }
    }

    fn render_marker(&self, id: BlockId, role: &Role, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let style = style::text_style(role, cx);
        let slot = h_flex().flex_none().w(INDENT).h(style.line_height);
        match role {
            Role::Bullet { level } => {
                let size = px(5.);
                let dot = div().size(size).when(level % 3 < 2, |dot| dot.rounded_full());
                let ink = theme.muted_foreground;
                let dot = if level % 3 == 1 { dot.border_1().border_color(ink) } else { dot.bg(ink) };
                slot.pl(px(5.)).child(dot).into_any_element()
            }
            Role::Numbered(number) => slot
                .pr_1p5()
                .text_size(style.size)
                .line_height(style.line_height)
                .text_color(theme.muted_foreground)
                .whitespace_nowrap()
                .child(number.clone())
                .into_any_element(),
            Role::Task { done } => slot
                // The box must not move the caret into its line.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Checkbox::new(("task", id.0))
                        .checked(*done)
                        .accessibility_label(self.text_of(id).to_owned())
                        .disabled(self.read_only)
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_task(id, cx))),
                )
                .into_any_element(),
            _ => slot.into_any_element(),
        }
    }

    /// Checks a task off without moving the caret to it.
    fn toggle_task(&mut self, id: BlockId, cx: &mut Context<Self>) {
        self.edit(cx, |core| core.toggle_todo(id));
        self.reveal_caret = false;
    }

    pub(super) fn render_text(
        &mut self,
        id: BlockId,
        role: &Role,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = style::text_style(role, cx);
        let align = match self.core.block(id).map(|block| block.align) {
            Some(Align::Center) => TextAlign::Center,
            Some(Align::Right) => TextAlign::Right,
            _ => TextAlign::Left,
        };
        let mistakes = self.mistakes_in(id, window, cx);
        let empty = RichText::default();
        let rich = self.core.text_of(id).unwrap_or(&empty);
        let styled = if rich.is_empty() {
            StyledText::plain(self.placeholder(id, role), cx.theme().muted_foreground.opacity(0.7), &style)
        } else {
            let variables = if self.options.has_variables { variable_ranges(&rich.text) } else { Vec::new() };
            let display = is_display_equation(rich, align);
            StyledText::marked(rich, display, &variables, self.options.is_known_target, &self.equations, &style)
                .with_mistakes(&mistakes, &style)
        };
        let known = self.options.is_known_target;
        let targets = rich
            .spans()
            .filter(|(_, marks)| match marks.link.as_deref().map(LinkTarget::parse) {
                Some(LinkTarget::Note(target)) => known(target),
                _ => false,
            })
            .map(|(range, _)| range)
            .collect();
        self.text_element(id, styled, style, window, cx).align(align).clickable(targets).into_any_element()
    }

    fn placeholder(&self, id: BlockId, role: &Role) -> SharedString {
        match role {
            _ if self.is_empty() => self.options.placeholder.clone(),
            Role::Heading(_) => "Heading".into(),
            Role::Paragraph if self.core.sel.head.block == id && !self.core.is_in_table(id) && !self.read_only => {
                "Type / to insert".into()
            }
            _ => SharedString::default(),
        }
    }

    /// The text of a block with the part of the selection and the caret in it.
    pub(super) fn text_element(
        &self,
        id: BlockId,
        text: StyledText,
        style: TextStyle,
        window: &Window,
        cx: &App,
    ) -> RichTextElement {
        let theme = cx.theme();
        let has_caret = self.core.sel.head.block == id
            && self.core.sel.is_collapsed()
            && self.core.cell_sel.is_none()
            && self.focus.is_focused(window)
            && self.blink.read(cx).is_visible();
        let caret = has_caret.then(|| Caret { stop: self.caret_stop(), color: theme.caret });
        let composing = self.composing.as_ref().filter(|(block, _)| *block == id).map(|(_, range)| range.clone());
        RichTextElement::new(id, text, style, self.layouts.clone())
            .selection(self.selected_range(id), theme.selection)
            .composing(composing)
            .caret(caret)
    }

    fn selected_range(&self, id: BlockId) -> Option<std::ops::Range<usize>> {
        let selection = self.core.sel;
        if selection.is_collapsed() || self.core.cell_sel.is_some() {
            return None;
        }
        if selection.anchor.block == selection.head.block {
            return self.core.range_in(id, &[]);
        }
        let units = self.units();
        let mut range = self.core.range_in(id, &units)?;
        // Past the end, to show that the line break is selected too.
        if self.core.ordered_in(&units).1.block != id {
            range.end += 1;
        }
        Some(range)
    }

    /// A block without text, which the caret selects as a whole.
    pub(super) fn atomic(&self, id: BlockId, content: impl IntoElement, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let selected = if self.core.sel.anchor.block == self.core.sel.head.block {
            self.core.sel.head.block == id
        } else {
            self.core.atomic_selected(id, &self.units())
        };
        let bounds = self.block_bounds.clone();
        div()
            .relative()
            .w_full()
            .child(content)
            .child(
                canvas(
                    move |at, _, _| {
                        bounds.borrow_mut().insert(id, at);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
                .top_0()
                .left_0(),
            )
            .when(selected, |block| {
                block.child(div().absolute().inset_0().rounded(theme.radius).bg(theme.selection.opacity(0.5)))
            })
            .into_any_element()
    }
}

/// The engine has an equation between `$$` lines as a centered paragraph with
/// nothing else in it.
fn is_display_equation(rich: &RichText, align: TextAlign) -> bool {
    let mut spans = rich.spans();
    let (Some((_, marks)), None) = (spans.next(), spans.next()) else { return false };
    align == TextAlign::Center && marks.inline.as_ref().is_some_and(|inline| inline.equation().is_some())
}
