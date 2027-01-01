//! Code blocks, and the diagrams written in them.

use crate::design::{Pointer, TipExt, icon};
use crate::editor::block::{R, outer_ring};
use crate::editor::core;
use crate::editor::view::{Editor, Menu};
use crate::model::{Align, Block, BlockId, BlockKind};
use crate::rich_text::runs::TextSpec;
use crate::rich_text::text::RichTextElement;
use crate::theme;
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::collections::HashMap;

impl R<'_> {
    /// The code column. Unwrapped code scrolls sideways in it, with the wide
    /// table's thin scrollbar in the padding `below` the last line.
    fn code_column(&self, id: BlockId, wrap: bool, el: RichTextElement, below: f32) -> AnyElement {
        if wrap {
            return div().flex_1().min_w_0().overflow_hidden().child(el).into_any_element();
        }
        let (scroll, bar) = self
            .ed
            .code_hscroll
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| (ScrollHandle::new(), Default::default()))
            .clone();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .id(("code-scroll", id.0))
                    .w_full()
                    .flex()
                    .overflow_x_scroll()
                    .track_scroll(&scroll)
                    .child(RichTextElement { fit_content: true, ..el }),
            )
            .child(
                super::scrollbar::table_scrollbar(scroll, bar)
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(-below))
                    .h(px(12.)),
            )
            .into_any_element()
    }
}

/// A code block's Line numbers (on unless turned off in its menu).
fn code_lines(b: &Block) -> bool {
    !matches!(b.kind, BlockKind::Code { lines: false, .. })
}

impl R<'_> {
    /// A Mermaid block's diagram (mermaid.rs) with its state: below the code
    /// (`below`) while the caret is in the block, else in its place (`top`
    /// clears the toolbar), where a click puts the caret in the code.
    /// The flag: the code shows too (an error with no earlier diagram to keep).
    fn diagram(
        &self,
        b: &Block,
        below: bool,
        top: f32,
        side: f32,
        cx: &mut Context<Editor>,
    ) -> Option<(AnyElement, bool)> {
        if b.text.text.trim().is_empty() {
            return None;
        }
        let id = b.id;
        // Shrunk to the text column (inside columns or cells it may still clip).
        let avail = (self.ed.content_width() - 2. * side - 2.).max(40.);
        let (shown, note, code_too) = match crate::mermaid::look(id.0, &b.text.text, avail, cx) {
            crate::mermaid::Look::Ready(d) => (Some(d), None, false),
            crate::mermaid::Look::Pending(d) => {
                let note = d.is_none().then(|| "Drawing the diagram…".to_string());
                (d, note, false)
            }
            // With no earlier diagram to keep, the code shows above the error.
            crate::mermaid::Look::Failed(m, d) => {
                let m: Vec<&str> = m.lines().take(6).collect();
                let code_too = d.is_none();
                (d, Some(format!("{}{}", "Diagram error: ", m.join("\n"))), code_too)
            }
        };
        let below = below || code_too;
        // Enlarge: the viewer the images open in, to zoom and pan; in the
        // diagram's top right on hover, as a picture's toolbar shows.
        let g = SharedString::from(format!("code-{}", id.0));
        let button = |name: &'static str, right: f32| {
            div()
                .id((name, id.0))
                .absolute()
                .top(px(if below { 12. } else { top }))
                .right(px(right))
                .size(px(28.))
                .rounded(px(6.))
                .bg(Theme::bg_body())
                .border_1()
                .border_color(Theme::line_border())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .opacity(0.)
                .group_hover(g.clone(), |s| s.opacity(1.))
                .hover(|s| s.bg(Theme::fill_hover()))
        };
        let copy = shown.clone().map(|d| {
            button("diagram-copy", side + 32.)
                .tip_above("Copy", None)
                .child(icon("copy", 16., Theme::icon()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        let (diagram, renderer) = (d.clone(), cx.svg_renderer());
                        let png = cx.background_executor().spawn(async move { diagram.png(renderer) });
                        cx.spawn(async move |editor, cx| {
                            let image = png.await;
                            let _ = editor.update(cx, |e, cx| {
                                let Some(image) = image else { return e.toast("Couldn't draw the picture", cx) };
                                cx.write_to_clipboard(ClipboardItem::new_image(&image));
                                e.toast_kind(crate::design::ToastTone::Success, "Image copied", cx);
                            });
                        })
                        .detach();
                    }),
                )
        });
        let expand = shown.clone().map(|d| {
            button("diagram-expand", side)
                .tip_above("View larger", None)
                .child(icon("maximize", 16., Theme::icon()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        e.open_diagram(id, d.clone(), window, cx);
                    }),
                )
        });
        let pic = shown.map(|d| {
            let k = (avail / d.size.0).min(1.);
            div()
                .w(px(d.size.0 * k))
                .h(px(d.size.1 * k))
                .max_w_full()
                .child(img(d.source()).size_full().object_fit(ObjectFit::Contain))
        });
        Some((
            div()
                .id(("code-diagram", id.0))
                .relative()
                .when(below, |d| d.mt(px(-4.)).pt(px(12.)).border_t_1().border_color(Theme::line_divider()))
                .when(!below, |d| d.pt(px(top)))
                .pb(px(12.))
                .px(px(side))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .children(pic)
                .children(copy)
                .children(expand)
                .children(note.map(|n| {
                    div()
                        .w_full()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(Theme::text_caption())
                        .child(n)
                }))
                .when(!below && !self.ed.read_only, |d| {
                    d.cursor_text().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            e.core.clear_block_sel();
                            e.menu = None;
                            e.core.caret_to_end_of(id);
                            window.focus(&e.focus, cx);
                            cx.notify();
                        }),
                    )
                })
                .into_any_element(),
            code_too,
        ))
    }
}

impl Editor {
    /// Hide diagram / Show diagram on a Mermaid block: a saved property, like Wrap.
    fn toggle_diagram(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        self.core.checkpoint(core::EditKind::Other);
        if let Some(b) = self.core.block_mut(id)
            && let BlockKind::Code { show_code, .. } = &mut b.kind
        {
            *show_code = !*show_code;
        }
        self.changed_preserving_viewport(window, cx);
    }

    /// The row of a Mermaid block the caret is in shows its code too.
    pub(super) fn diagram_nonce(&self, focused: bool) -> Option<(BlockId, u64)> {
        let id = self.core.sel.head.block;
        let on = focused
            && !self.read_only
            && matches!(self.core.kind_of(id), Some(BlockKind::Code { lang, show_code: false, .. }) if lang == crate::mermaid::LANG);
        on.then(|| (id, 0x6d65_726d_u64.wrapping_mul(id.0 | 1)))
    }
}

/// Wrapped rows per hard line of every laid-out code block.
pub(super) fn code_rows(
    cache: &HashMap<BlockId, crate::rich_text::layout::TextLayout>,
) -> HashMap<BlockId, Vec<usize>> {
    cache.iter().filter(|(_, l)| l.mono).map(|(id, l)| (*id, l.rows_per_line())).collect()
}

impl R<'_> {
    pub(super) fn code_block(&self, b: &Block, lang: &str, wrap: bool, cx: &mut Context<Editor>) -> AnyElement {
        let id = b.id;
        let g = SharedString::from(format!("code-{}", id.0));
        let line = theme::CODE_LINE;
        let spec = TextSpec {
            size: theme::CODE_SIZE,
            line_height: line,
            weight: FontWeight::NORMAL,
            color: Theme::text_code(),
            mono: true,
            wrap,
            ..TextSpec::body()
        };
        // Line numbers follow the wrapped rows of the last layout.
        let rows_per_line: Vec<usize> = {
            let hard = b.text.text.split('\n').count();
            let mut v = vec![1; hard];
            if wrap && let Some(rows) = self.ed.code_rows.get(&id) {
                for (n, r) in v.iter_mut().zip(rows) {
                    *n = (*r).max(1);
                }
            }
            v
        };
        let text = b.text.text.clone();
        let mut el = self.text_el(id, &b.text, spec, Align::Left, None);
        if lang != "Plain Text" {
            let lang = lang.to_string();
            el.highlight = Some(Box::new(move |t| crate::highlight::spans(&lang, t)));
        }
        // Header: fold triangle, caption at x 29, then the toolbar (22 tall,
        // right-aligned), revealed on hover / while editing.
        let editing = self.focused && self.ed.core.sel.head.block == id;
        // Its language list open: the toolbar stays with the button it hangs from.
        let lang_open = matches!(&self.ed.menu, Some(Menu::Lang { block, .. }) if *block == id);
        let folded = b.folded;
        let show_code = matches!(b.kind, BlockKind::Code { show_code: true, .. });
        let mermaid = !folded && lang == crate::mermaid::LANG;
        // A Mermaid block shows its diagram, under the code while the caret is in it.
        let reveal = editing && !self.ed.read_only;
        let diagram = if mermaid && !show_code { self.diagram(b, reveal, 40., 20., cx) } else { None };
        let (diagram, code_too) = diagram.map_or((None, false), |(d, c)| (Some(d), c));
        // Handle hovered / its menu open (`.hovered`): light blue ring
        // over a clear body so the block tint shows; block-selected: blue
        // border on the gray body.
        let menu_on =
            matches!(&self.ed.menu, Some(Menu::Block { block, .. }) | Some(Menu::Add { block, .. }) if *block == id);
        let selected = !menu_on && self.selected.contains(&id);
        let header_btn = |id_s: &'static str| {
            div()
                .id((id_s, id.0))
                .relative()
                .h(px(22.))
                .pl(px(2.))
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(4.))
                .text_size(px(14.))
                .line_height(px(22.))
                .text_color(Theme::text_caption())
                .cursor_control()
                .hover(|s| s.bg(Theme::fill_hover_strong()))
                .active(|s| s.bg(crate::theme::adapt(rgba(0x1f232933).into())))
        };
        // 1px divider centred in the 17px gap after a toolbar item.
        let sep =
            |right: f32| div().absolute().top(px(3.)).right(px(right)).w(px(1.)).h(px(16.)).bg(Theme::line_divider());
        let lang_btn = if folded {
            // Folded: the language is a plain label.
            div()
                .relative()
                .h(px(22.))
                .px(px(4.))
                .flex()
                .items_center()
                .text_size(px(14.))
                .text_color(Theme::text_caption())
                .child(SharedString::from(lang.to_string()))
                .child(sep(-8.))
                .into_any_element()
        } else {
            header_btn("code-lang")
                .px(px(0.))
                .gap(px(0.))
                .text_color(Theme::text())
                .child(div().px(px(4.)).child(SharedString::from(lang.to_string())))
                .child(icon("caret-down", 14., Theme::icon()))
                .child(sep(-8.))
                .child({
                    let m = self.ed.lang_btns.clone();
                    canvas(
                        move |b, _, _| {
                            m.borrow_mut().insert(id, b);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0()
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        e.open_lang_menu(id, window, cx);
                    }),
                )
                .into_any_element()
        };
        let caption = self.ed.caption_field(id).map(|f| {
            div()
                .id(("code-caption", id.0))
                .flex_1()
                .min_w(px(50.))
                .ml(px(28.))
                .mr(px(16.))
                .h(px(30.))
                .flex()
                .child(f)
                // The field takes the click; keep the page from moving the caret.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|e, _, _, cx| {
                        cx.stop_propagation();
                        e.core.clear_block_sel();
                        e.menu = None;
                        cx.notify();
                    }),
                )
        });
        let fold_btn = div()
            .id(("code-fold", id.0))
            .absolute()
            .left(px(3.))
            .top(px(7.))
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_control()
            .when(!folded, |d| d.opacity(0.).group_hover(g.clone(), |s| s.opacity(1.)))
            .child(
                div()
                    .size(px(16.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(Theme::fill_hover()))
                    .child(icon(if folded { "code-fold-right" } else { "code-fold-down" }, 12., Theme::icon())),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    // Saved with the document; a caret in the hidden code leaves for the
                    // block (it opens again if the caret comes back).
                    e.core.set_code_folded(id, !folded);
                    e.keep_read_only_fold();
                    e.changed_preserving_viewport(window, cx);
                }),
            );
        let border = if menu_on {
            Theme::code_hover_ring()
        } else if selected {
            Theme::primary_500()
        } else {
            Theme::line_border()
        };
        div()
            .relative()
            .group(g.clone())
            .rounded(px(theme::CODE_RADIUS))
            .border_1()
            .border_color(border)
            .when(!menu_on, |d| d.bg(Theme::bg_overlay()))
            .when(menu_on, |d| d.child(outer_ring(Theme::code_hover_ring())))
            // Pointer over the block: the 1px primary outline of the resizable box.
            // (A group can't group-hover itself; its own hover is the same thing.)
            .when(!folded && !menu_on && !selected, |d| d.hover(|s| s.border_color(Theme::primary_500())))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(32.))
                    .pt(px(8.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .font_family(theme::UI_FONT)
                    .children(caption)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(17.))
                            .when(!editing && !lang_open, |d| d.opacity(0.).group_hover(g.clone(), |s| s.opacity(1.)))
                            .child(lang_btn)
                            .when(!folded, |d| {
                                d.child(
                                    header_btn("code-wrap")
                                        .child(icon("wrap-text", 16., Theme::icon()))
                                        .child(if wrap { "Unwrap lines" } else { "Wrap lines" })
                                        .child(sep(-9.))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |e, _, window, cx| {
                                                cx.stop_propagation();
                                                e.core.checkpoint(core::EditKind::Other);
                                                if let Some(b) = e.core.block_mut(id)
                                                    && let BlockKind::Code { wrap, .. } = &mut b.kind
                                                {
                                                    *wrap = !*wrap;
                                                }
                                                e.changed_preserving_viewport(window, cx);
                                            }),
                                        ),
                                )
                            })
                            .when(mermaid, |d| {
                                d.child(
                                    header_btn("code-view")
                                        .child(icon(
                                            if show_code { "view-preview" } else { "code" },
                                            16.,
                                            Theme::icon(),
                                        ))
                                        .child(if show_code { "Show diagram" } else { "Hide diagram" })
                                        .child(sep(-9.))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |e, _, window, cx| {
                                                cx.stop_propagation();
                                                e.toggle_diagram(id, window, cx);
                                            }),
                                        ),
                                )
                            })
                            .child(
                                header_btn("code-copy")
                                    .child(icon("copy", 16., Theme::icon()))
                                    .child("Copy")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                        }),
                                    ),
                            ),
                    ),
            )
            .child(fold_btn)
            .when(folded, |d| d.child(div().h(px(38.))))
            .when(!folded && (diagram.is_none() || reveal || code_too), |d| {
                d.child(
                    div()
                        .pt(px(40.))
                        .pb(px(26.))
                        .pr(px(20.))
                        .flex()
                        // Without line numbers the text keeps the right edge's 20px inset; turned
                        // off on this block, it lines up with the caption (ml 28) instead.
                        .when(!(code_lines(b)), |d| d.pl(px(if code_lines(b) { 20. } else { 28. })))
                        .when(code_lines(b), |d| {
                            d.child(
                                // Number box spans x 0..36 of the outer block, text starts at 60.
                                div()
                                    .flex_none()
                                    .w(px(35.))
                                    .mr(px(24.))
                                    .flex()
                                    .flex_col()
                                    .items_end()
                                    .font_family(theme::CODE_FONT)
                                    .text_size(px(14.))
                                    .line_height(px(line))
                                    .text_color(Theme::text_caption())
                                    .children(
                                        rows_per_line
                                            .iter()
                                            .enumerate()
                                            .map(|(i, n)| div().h(px(line * *n as f32)).child(format!("{}", i + 1))),
                                    ),
                            )
                        })
                        .child(self.code_column(id, wrap, el, 14.)),
                )
            })
            .children(diagram)
            .into_any_element()
    }
}
