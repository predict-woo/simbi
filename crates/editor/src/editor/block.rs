//! Drawing a block: its text, its list marker or bar, and the blocks in it.

use crate::design::{Pointer, TipExt, icon};
use crate::editor::core;
use crate::editor::core::Unit;
use crate::editor::drag::motion::Shift;
use crate::editor::drag::place::Flow;
use crate::editor::render::block_placeholder;
use crate::editor::rows::{kept_as_is, visible_with_gaps};
use crate::editor::view::{BoundsMap, Editor, Menu};
use crate::model::{Align, Block, BlockId, BlockKind, RichText};
use crate::rich_text::layout::LayoutCache;
use crate::rich_text::runs::TextSpec;
use crate::rich_text::text::RichTextElement;
use crate::theme;
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Per-frame render context shared by all blocks.
pub(super) struct R<'a> {
    pub(crate) ed: &'a Editor,
    /// The page's units, listed the first time a row asks (only a selection's rows do).
    pub(crate) units: Rc<std::cell::OnceCell<Vec<Unit>>>,
    /// Equation numbers before each block that has equations.
    pub(crate) eqnos: Rc<HashMap<BlockId, u32>>,
    pub(crate) focused: bool,
    pub(crate) selected: Rc<HashSet<BlockId>>,
    pub(crate) targets: RefCell<Vec<BlockId>>,
    /// A block whose children are list rows of their own (not drawn inside it).
    pub(crate) flat: Option<BlockId>,
    pub(crate) cache: LayoutCache,
    pub(crate) bounds: BoundsMap,
    /// Drawing the drag ghost: a static copy (no handle, selection or caret)
    /// laid out apart from the page.
    pub(crate) ghost: bool,
}

/// `box-shadow: 0 0 0 1px` around a radius-8 bordered box. (A GPUI shadow
/// fills its whole rect, which shows through a box without a fill.)
pub(super) fn outer_ring(color: Hsla) -> Div {
    div()
        .absolute()
        .top(px(-2.))
        .left(px(-2.))
        .right(px(-2.))
        .bottom(px(-2.))
        .rounded(px(9.))
        .border_1()
        .border_color(color)
}

/// Inherited per-subtree settings.
#[derive(Clone, Copy)]
pub(super) struct Env {
    /// List nesting depth (marker style cycles with it).
    pub(crate) depth: usize,
    /// Inside a table cell (14/22 text, no handles).
    pub(crate) cell: bool,
    /// Text color override from a quote or callout.
    pub(crate) color: Option<Hsla>,
    /// Inside a callout: its children show no handle of their own; hovering
    /// them targets the callout.
    pub(crate) in_callout: bool,
    /// A block of the page itself (not nested in another block).
    pub(crate) root: bool,
    /// In a row of pictures (`fdl_core::picture::picture_row`): a picture fills its column.
    pub(crate) row: bool,
    /// Inside a quote (marks dimmed, see `TextSpec::dim_marks`).
    pub(crate) quote: bool,
    /// Width of the text column this subtree lays out in (0 in table cells).
    pub(crate) width: f32,
    /// In a table column whose Wrap is off (and not being typed in): each line kept to one row,
    /// cut with an ellipsis.
    pub(crate) nowrap: bool,
}

pub(super) const TEXT_PLACEHOLDER: &str = "Type / to insert content";

pub(super) fn record_bounds(id: BlockId, map: BoundsMap) -> impl IntoElement {
    canvas(
        move |b, _, _| {
            map.borrow_mut().insert(id, crate::editor::drag::motion::undrawn(b));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl R<'_> {
    /// `units`, listed now if no row asked yet this frame.
    pub(crate) fn units(&self) -> &[Unit] {
        self.units.get_or_init(|| self.ed.core.units())
    }

    pub(super) fn text_el(
        &self,
        id: BlockId,
        text: &RichText,
        mut spec: TextSpec,
        align: Align,
        placeholder: Option<SharedString>,
    ) -> RichTextElement {
        let core = &self.ed.core;
        let bm = core.in_block_mode() || self.ghost;
        let sel = core.sel;
        spec.link_underline = !bm && self.focused && sel.head.block == id;
        // Vim's Visual covers the character under the caret, and the caret stays shown in it.
        let visual = !bm && self.ed.vim_in_visual();
        let selection = if bm {
            None
        } else if visual {
            self.ed.vim_visual_range_in(id, self.units())
        } else if sel.is_collapsed() {
            None
        }
        // within one block: no need of the page's units (listing them took a frame ~3 ms in a million characters)
        else if sel.anchor.block == sel.head.block {
            (sel.head.block == id).then(|| {
                let (s, e) = core.ordered();
                s.offset..e.offset
            })
        } else {
            core.range_in(id, self.units())
        };
        let caret_here = !bm && core.cell_sel.is_none() && sel.head.block == id && (sel.is_collapsed() || visual);
        RichTextElement {
            id,
            text: text.clone(),
            spec,
            align,
            placeholder,
            placeholder_color: None,
            placeholder_dx: 0.,
            selection,
            secondary_ends: self.ed.multi_ends.iter().filter(|p| p.block == id).map(|p| p.offset).collect(),
            secondary: if bm || core.extra.is_empty() || !self.ed.multi_allowed() {
                Vec::new()
            } else {
                core.extra
                    .iter()
                    .filter_map(|s| {
                        if s.is_collapsed() && !(self.focused && self.ed.caret_visible) {
                            return None;
                        }
                        core.selection_range(*s, id, self.units()).filter(|r| !r.is_empty() || s.is_collapsed())
                    })
                    .collect()
            },
            caret: caret_here.then_some(sel.head.offset),
            caret_row_end: caret_here && self.ed.caret_row_end == Some((id, sel.head.offset)),
            marked: self.ed.marked.as_ref().filter(|(b, _)| *b == id && !self.ghost).map(|(_, r)| r.clone()),
            cache: self.cache.clone(),
            show_caret: caret_here && self.focused && self.ed.caret_visible && !self.ed.read_only,
            block_caret: !self.ghost && self.ed.vim_block_caret(),
            line_select: visual && self.ed.vim.is_visual_line(),
            highlight: None,
            found: if self.ghost { vec![] } else { self.ed.find_hits(id) },
            spelling: if self.ghost { vec![] } else { self.ed.spell_marks(id, text) },
            eq_counter: self.eqnos.get(&id).copied().unwrap_or(0),
            scroll: None,
            fit_content: false,
            inert: false,
            glide: (caret_here && self.focused && !self.ghost && !self.ed.read_only && crate::prefs::smooth_caret())
                .then(|| self.ed.caret_glide.clone()),
        }
    }

    fn caret_in_empty(&self, b: &Block) -> bool {
        let s = self.ed.core.sel;
        self.focused && !self.ed.core.in_block_mode() && s.is_collapsed() && s.head.block == b.id && b.text.is_empty()
    }

    /// An empty body (a single empty paragraph) keeps its hint even while the caret is in the title.
    fn only_empty_block(&self, b: &Block) -> bool {
        matches!(self.ed.core.doc.blocks.as_slice(), [only] if only.id == b.id && b.text.is_empty() && b.children.is_empty())
    }

    fn block_placeholder(&self, b: &Block, env: Env) -> Option<SharedString> {
        let show_text_hint = (self.caret_in_empty(b) || self.only_empty_block(b)) && self.ed.slash.is_none();
        block_placeholder(&b.kind, b.text.is_empty(), env.cell, self.ed.read_only, show_text_hint)
    }

    /// A column of sibling blocks with collapsed margins and heading folding.
    pub(crate) fn blocks(&self, list: &[Block], env: Env, cx: &mut Context<Editor>) -> Div {
        let mut col = div().flex().flex_col().w_full();
        // While blocks move: the container these are in, to make room in.
        let flow = list
            .first()
            .filter(|_| !self.ghost && self.ed.drag_fx_live())
            .and_then(|b| self.ed.core.parent_of(b.id))
            .map(|p| Flow::In(p.id));
        let mut slot = flow.and_then(|f| self.ed.drag_slot_at(f));
        for (i, gap) in visible_with_gaps(list, env) {
            if slot.is_some_and(|at| at <= i) {
                slot = None;
                col = col.child(self.ed.slot_el());
            }
            // Nested rows are drawn here rather than by `render_item`, so the
            // Version history tint has to be applied on this wrapper.
            let el = div().mt(px(gap)).child(self.block(&list[i], list, i, Env { root: false, ..env }, cx));
            col = col.child(Shift::wrap(el, flow.and_then(|f| self.ed.drawn_shift(f, i, list[i].id))));
        }
        if slot.is_some() {
            col = col.child(self.ed.slot_el());
        }
        col
    }

    /// `.fold-handler`: an 18×16 box (2px left padding) 20px left of the
    /// block, shown while the block is hovered and always once folded. The
    /// triangle turns −90° over .2s ease-out.
    fn fold_button(&self, b: &Block, env: Env, cx: &mut Context<Editor>) -> Option<AnyElement> {
        if env.cell || env.in_callout || self.ghost || !self.ed.core.can_fold(b.id) {
            return None;
        }
        if !b.folded && self.ed.handle_block() != Some(b.id) {
            return None;
        }
        let top = (self.spec_for(b, env).line_height - 16.) / 2.;
        // Grid columns drop the padding; a quote's own children sit left of its bar.
        let (edge, pad) = match self.ed.core.parent_of(b.id).map(|p| &p.kind) {
            Some(BlockKind::Quote) => (-34., 2.),
            _ => (-20., 2.),
        };
        let rtl = block_rtl(b);
        let k = match self.ed.fold_anim {
            Some((id, t0)) if id == b.id => (t0.elapsed().as_secs_f32() / 0.2).min(1.),
            _ => 1.,
        };
        let eased = 1. - (1. - k).powi(3);
        let turn = if b.folded { eased } else { 1. - eased };
        let id = b.id;
        Some(
            div()
                // A new id per state, so the open tooltip restarts with the new label.
                .id((if b.folded { "unfold" } else { "fold" }, id.0))
                .group("fold-handler")
                .absolute()
                .when(!rtl, |d| d.left(px(edge)).pl(px(pad)))
                .when(rtl, |d| d.right(px(edge)).pr(px(pad)))
                .top(px(top))
                .w(px(16. + pad))
                .h(px(16.))
                .cursor_control()
                .child(
                    icon("triangle-down", 16., Theme::icon())
                        .group_hover("fold-handler", |s| s.text_color(Theme::text()))
                        .with_transformation(Transformation::rotate(radians(
                            if rtl { std::f32::consts::FRAC_PI_2 } else { -std::f32::consts::FRAC_PI_2 } * turn,
                        ))),
                )
                .tip_above(if b.folded { "Expand" } else { "Collapse" }, None)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        let selection = (e.core.sel, e.core.block_sel);
                        e.core.toggle_fold(id);
                        e.core.fix_selection();
                        e.keep_read_only_fold();
                        e.fold_anim = Some((id, std::time::Instant::now()));
                        if selection == (e.core.sel, e.core.block_sel) {
                            e.changed_preserving_viewport(window, cx);
                        } else {
                            // A caret hidden by the fold was moved to its heading.
                            e.changed(window, cx);
                        }
                    }),
                )
                .into_any_element(),
        )
    }
}

/// A divider (`hr`) in the theme's line style and width, centred in `height`.
pub(super) fn divider(height: f32, color: Hsla) -> AnyElement {
    div()
        .h(px(height))
        .w_full()
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    let y = b.center().y;
                    window
                        .paint_quad(fill(Bounds::new(point(b.left(), y - px(0.5)), size(b.size.width, px(1.))), color));
                },
            )
            .size_full(),
        )
        .into_any_element()
}

impl R<'_> {
    fn spec_for(&self, b: &Block, env: Env) -> TextSpec {
        let mut spec = TextSpec::body();
        if env.cell {
            // (at the page's size in a card note too: the columns' widths are the file's, measured for that)
            (spec.size, spec.line_height) = (theme::TABLE_SIZE, theme::TABLE_LINE);
        }
        if env.nowrap {
            spec.wrap = false;
            spec.ellipsis = true;
        }
        if let BlockKind::Heading { level, .. } = b.kind {
            let m = theme::heading_metrics(level);
            spec.size = m.size;
            spec.line_height = m.line_height;
            spec.weight = theme::HEADING_WEIGHT;
            spec.letter_spacing = spec.size * -0.02;
        }
        spec.dim_marks = env.quote;
        if let Some(c) = env.color {
            spec.color = c;
        }
        if let BlockKind::Todo { done: true } = b.kind {
            spec.color = Theme::todo_done();
            spec.strike_all = true;
        }
        footnote_def_style(b, &mut spec, Theme::text_caption());
        spec.variables = self.ed.options.has_variables;
        spec.is_known_target = self.ed.options.is_known_target;
        spec
    }
}

/// A Markdown footnote's `[^id]: …` line: as footnotes are set, smaller (.875em) and in the caption colour.
fn footnote_def_style(b: &Block, spec: &mut TextSpec, caption: Hsla) {
    if b.kind != BlockKind::Text || fdl_core::paste::footnote_def(&b.text.text).is_none() {
        return;
    }
    spec.size *= 0.875;
    spec.line_height *= 0.875;
    spec.color = caption;
}

impl R<'_> {
    pub(super) fn block(
        &self,
        b: &Block,
        siblings: &[Block],
        idx: usize,
        env: Env,
        cx: &mut Context<Editor>,
    ) -> AnyElement {
        if !env.cell && !env.in_callout && !self.ghost {
            self.targets.borrow_mut().push(b.id);
        }
        let content: AnyElement = match &b.kind {
            BlockKind::Text | BlockKind::Heading { .. } => self.text_block(b, env, cx),
            BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => {
                self.list_item(b, siblings, idx, env, cx)
            }
            BlockKind::Code { lang, wrap, .. } => self.code_block(b, lang, *wrap, cx),
            BlockKind::Quote => {
                let (indent, bar) = (theme::QUOTE_INDENT, theme::QUOTE_BAR);
                let rtl = block_rtl(b);
                div()
                    .relative()
                    .when(!rtl, |d| d.pl(px(indent)))
                    .when(rtl, |d| d.pr(px(indent)))
                    .child(
                        div()
                            .absolute()
                            .when(!rtl, |d| d.left_0())
                            .when(rtl, |d| d.right_0())
                            .top_0()
                            .bottom_0()
                            .w(px(bar))
                            .rounded(px((bar / 2.).min(1.)))
                            .bg(Theme::quote_bar()),
                    )
                    .child(self.blocks(
                        &b.children,
                        Env { color: Some(Theme::text_caption()), quote: true, width: env.width - indent, ..env },
                        cx,
                    ))
                    .into_any_element()
            }
            BlockKind::Callout { emoji, bg, border, text_color, .. } => {
                // No colour of its own: the base's light orange, or the theme's.
                let bgc = bg
                    .as_ref()
                    .and_then(|c| theme::callout_bg(&c.0))
                    .or_else(|| theme::callout_bg("light-orange"))
                    .unwrap_or(theme::c(0xfff5eb));
                let bc = border
                    .as_ref()
                    .and_then(|c| theme::callout_border(&c.0))
                    .or_else(|| theme::callout_border("orange"))
                    .unwrap_or(theme::c(0xfed4a4));
                let tc = text_color.as_ref().and_then(|c| theme::text_color(&c.0)).or(env.color);
                let id = b.id;
                let rtl = block_rtl(b);
                // `.docx-callout-block.hovered` (handle menu open): `--B200` ring;
                // `.selected`: `--text-link-hover` border. Both drop the fill
                // so the block tint shows.
                let menu_on = matches!(&self.ed.menu, Some(Menu::Block { block, .. }) | Some(Menu::Add { block, .. }) if *block == id);
                let selected = !menu_on && self.selected.contains(&id);
                div()
                    .relative()
                    .flex()
                    .when(rtl, |d| d.flex_row_reverse())
                    .px(px(theme::CALLOUT_PAD))
                    .py(px(theme::CALLOUT_PAD))
                    .rounded(px(theme::CALLOUT_RADIUS))
                    .border_1()
                    .border_color(if menu_on {
                        Theme::code_hover_ring()
                    } else if selected {
                        Theme::primary_500()
                    } else {
                        bc
                    })
                    .when(!menu_on && !selected, |d| d.bg(bgc))
                    .when(menu_on, |d| d.child(outer_ring(Theme::code_hover_ring())))
                    .child(
                        div()
                            .id(("callout-emoji", id.0))
                            .flex_none()
                            .size(px(24.))
                            .mt(px((super::emoji_picker::callout_emoji_height(b.children.first().map(|c| &c.kind))
                                - 24.)
                                / 2.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(20.))
                            .line_height(px(24.))
                            .cursor_control()
                            .hover(|s| s.bg(Theme::fill_hover()))
                            .tip_above("Click to change icon", None)
                            .child(SharedString::from(emoji.clone()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |e, _, window, cx| {
                                    cx.stop_propagation();
                                    e.toggle_emoji_picker(super::emoji_picker::EmojiTarget::Callout(id), window, cx);
                                }),
                            ),
                    )
                    .child(div().flex_1().min_w_0().when(!rtl, |d| d.ml(px(8.))).when(rtl, |d| d.mr(px(8.))).child(
                        self.blocks(
                            &b.children,
                            Env {
                                color: tc,
                                in_callout: true,
                                width: env.width - (2. * theme::CALLOUT_PAD + 32. + 2.),
                                ..env
                            },
                            cx,
                        ),
                    ))
                    .into_any_element()
            }
            BlockKind::Divider => divider(25., Theme::line_divider()),
            BlockKind::Image { .. } => self.image(b, env, cx),
            BlockKind::Table(t) if self.ghost => self.ghost_table(b, t, env.width, cx),
            BlockKind::Table(t) => self.table(b, t, env.root, env.width, cx),
            kind => div()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(Theme::bg_overlay())
                .text_size(px(14.))
                .line_height(px(22.))
                .text_color(Theme::text_caption())
                .child(kept_as_is(kind))
                .into_any_element(),
        };
        let atomic_sel = !self.ghost
            && !b.kind.has_text()
            && !b.kind.is_container()
            && !self.ed.core.in_block_mode()
            && !self.ed.core.sel.is_collapsed()
            && self.ed.core.atomic_selected_by(b.id, || self.units());
        let atomic_caret = !self.ghost
            && !b.kind.has_text()
            && !b.kind.is_container()
            && !matches!(b.kind, BlockKind::Table(_) | BlockKind::Image { .. })
            && self.ed.core.sel.is_collapsed()
            && self.ed.core.sel.head.block == b.id
            && !self.ed.core.in_block_mode();
        let selected = self.selected.contains(&b.id) || atomic_sel;
        let handle = (!env.cell && !env.in_callout && !self.ghost && self.ed.handle_block() == Some(b.id))
            .then(|| {
                let first_line = match &b.kind {
                    BlockKind::Text
                    | BlockKind::Heading { .. }
                    | BlockKind::Bullet
                    | BlockKind::Ordered { .. }
                    | BlockKind::Todo { .. } => self.spec_for(b, env).line_height,
                    // Centered on the first code line (3px below the block top).
                    BlockKind::Code { .. } => 32.,
                    _ => 26.,
                };
                self.ed.handle(b.id, first_line, cx)
            })
            .flatten();
        // `.background-mask`: behind the block, inset like the selection
        // mask; a flattened subtree's rows continue it below.
        let bg = b.bg.as_ref().filter(|_| b.kind.takes_bg()).and_then(|c| theme::block_bg(&c.0)).map(|fill| {
            let m = div().absolute().top_0().left(px(-2.)).right(px(-2.)).bottom_0().bg(fill);
            if self.flat == Some(b.id) { m.rounded_t(px(6.)) } else { m.rounded(px(6.)) }
        });
        div()
            .relative()
            .w_full()
            .children(bg)
            .child(content)
            .child(record_bounds(b.id, self.bounds.clone()))
            .children(handle)
            .children(self.fold_button(b, env, cx))
            .when(!self.ghost && self.ed.is_dragged(b.id), |d| d.opacity(0.))
            .children(self.ed.drop_flash_el(b.id).filter(|_| !self.ghost))
            .when(atomic_caret && self.focused, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .rounded(px(4.))
                        .border_2()
                        .border_color(Theme::primary_500()),
                )
            })
            // A table draws its own selection (tinted bars and cells).
            .when(selected && !matches!(b.kind, BlockKind::Table(_)), |d| {
                // Rows of a flattened subtree continue the highlight below.
                let (tint, r) = self.ed.block_tint();
                let hl = div().absolute().top_0().left(px(-2.)).right(px(-2.)).bottom_0().bg(tint);
                d.child(if self.flat == Some(b.id) { hl.rounded_t(px(r)) } else { hl.rounded(px(r)) })
            })
            .into_any_element()
    }

    fn text_block(&self, b: &Block, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        let spec = self.spec_for(b, env);
        if !env.cell && self.ed.toc_shown(b, self.focused) {
            return self.toc(b, spec.size, spec.line_height, cx);
        }
        let placeholder = self.block_placeholder(b, env);
        let (lh, size, weight) = (spec.line_height, spec.size, spec.weight);
        let align = if b.align == Align::Justify && (env.cell || matches!(b.kind, BlockKind::Heading { .. })) {
            Align::Left
        } else {
            b.align
        };
        let mut el = self.text_el(b.id, &b.text, spec, align, placeholder);
        // A doc whose only block is empty shows the "first-line placeholder"
        // instead: #8f959e (measured) and 2px in from the content edge.
        if matches!(b.kind, BlockKind::Text) && self.only_empty_block(b) {
            el.placeholder_color = Some(Theme::text_placeholder());
            el.placeholder_dx = 2.;
        }
        let BlockKind::Heading { .. } = b.kind else {
            return div().child(el).child(self.children_of(b, env, cx)).into_any_element();
        };
        // `.heading-order`: a flex row of number + text, on one baseline.
        let rtl = block_rtl(b);
        let line = match self.ed.heading_orders.get(&b.id) {
            Some(order) => div()
                .flex()
                .when(rtl, |d| d.flex_row_reverse())
                .child(
                    div()
                        .flex_none()
                        .h(px(lh))
                        .px(px(2.))
                        .when(!rtl, |d| d.mr(px(6.)))
                        .when(rtl, |d| d.ml(px(6.)))
                        .rounded(px(2.))
                        .flex()
                        .items_center()
                        .whitespace_nowrap()
                        .font_family(crate::theme::NUMERAL_FONT)
                        .font_weight(weight)
                        .text_size(px(size))
                        .text_color(Theme::primary())
                        .child(order.clone()),
                )
                .child(div().flex_1().min_w_0().child(el))
                .into_any_element(),
            None => el.into_any_element(),
        };
        div().child(line).child(self.children_of(b, env, cx)).into_any_element()
    }

    fn list_item(&self, b: &Block, siblings: &[Block], idx: usize, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        let spec = self.spec_for(b, env);
        let lh = spec.line_height;
        let id = b.id;
        // An item that reads right to left (see `text::row_starts`) keeps its
        // marker on the right, beside the text.
        let rtl =
            b.align == crate::model::Align::Left && crate::bidi::rtl_line(b.text.text.split('\n').next().unwrap_or(""));
        let marker: AnyElement = match b.kind {
            // Drawn rather than typeset so the dot size (5.5) and its centring
            // on the line don't depend on how the font's bullet glyph renders.
            BlockKind::Bullet => {
                let c = Theme::list_marker();
                let dot = div().size(px(5.5)).flex_none();
                let dot = match env.depth % 3 {
                    0 => dot.rounded_full().bg(c),
                    1 => dot.rounded_full().border_1().border_color(c),
                    _ => dot.size(px(5.)).bg(c),
                };
                div()
                    .w(px(18.))
                    .when(!rtl, |d| d.pl(px(4.)).mr(px(6.)))
                    .when(rtl, |d| d.pr(px(4.)).ml(px(6.)).justify_end())
                    .flex()
                    .child(dot)
                    .into_any_element()
            }
            BlockKind::Ordered { .. } => div()
                .id(("ordered-number", id.0))
                .rounded(px(3.))
                .when(!self.ed.read_only, |d| d.cursor_control().hover(|s| s.bg(Theme::fill_hover())))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        if !e.read_only {
                            e.open_ordered_number(id, env.depth, ev.position, window, cx);
                        }
                    }),
                )
                .min_w(px(18.))
                .px(px(2.))
                .when(!rtl, |d| d.mr(px(6.)))
                .when(rtl, |d| d.ml(px(6.)))
                .whitespace_nowrap()
                .font_family(crate::theme::NUMERAL_FONT)
                .text_size(px(spec.size))
                .text_color(Theme::list_marker())
                .child(core::ordered_marker(core::ordered_number(siblings, idx), env.depth))
                .into_any_element(),
            _ => {
                let done = matches!(b.kind, BlockKind::Todo { done: true });
                let box_size = theme::TASK_SIZE;
                let check = Theme::primary_500();
                div()
                    .id(("todo", id.0))
                    .size(px(box_size))
                    .when(!rtl, |d| d.mr(px(8.)))
                    .when(rtl, |d| d.ml(px(8.)))
                    .rounded(px(theme::TASK_RADIUS))
                    .border_1()
                    .border_color(Theme::task_border())
                    .hover(|s| s.border_color(Theme::primary()))
                    .bg(crate::theme::raised(Theme::bg_body()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_control()
                    .when(done, |d| d.child(icon("todo-check", box_size * 0.875, check)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&e.focus, cx);
                            e.core.toggle_todo(id);
                            e.changed_preserving_viewport(window, cx);
                        }),
                    )
                    .into_any_element()
            }
        };
        let el = self.text_el(b.id, &b.text, spec, b.align, None);
        // A to-do row has no fill of its own, hovered or holding the caret, as no other block does.
        div()
            .child(
                div()
                    .id(("row", id.0))
                    .flex()
                    .when(rtl, |d| d.flex_row_reverse())
                    .child(div().flex_none().h(px(lh)).flex().items_center().child(marker))
                    .child(div().flex_1().min_w_0().child(el)),
            )
            .child(self.children_of(b, env, cx))
            .into_any_element()
    }

    fn children_of(&self, b: &Block, env: Env, cx: &mut Context<Editor>) -> Div {
        let rtl = block_rtl(b);
        if b.children.is_empty() || b.folded || self.flat == Some(b.id) {
            if b.children.is_empty() && !self.ghost && self.ed.drag_slot_at(Flow::In(b.id)) == Some(0) {
                let indent = theme::LIST_INDENT;
                return div().when(!rtl, |d| d.pl(px(indent))).when(rtl, |d| d.pr(px(indent))).child(self.ed.slot_el());
            }
            return div();
        }
        let indent = theme::LIST_INDENT;
        div()
            .when(!rtl, |d| d.pl(px(indent)))
            .when(rtl, |d| d.pr(px(indent)))
            .mt(px(theme::BLOCK_GAP))
            .child(self.blocks(&b.children, Env { depth: env.depth + 1, width: env.width - indent, ..env }, cx))
    }
}

/// Whether a block's decorations (quote bar, callout icon, heading number,
/// fold chevron, child indentation) belong on the right edge.
pub(super) fn block_rtl(b: &Block) -> bool {
    match &b.kind {
        BlockKind::Quote | BlockKind::Callout { .. } => b.children.first().is_some_and(block_rtl),
        _ => b.align == Align::Left && crate::bidi::rtl_line(b.text.text.split('\n').next().unwrap_or("")),
    }
}

#[cfg(test)]
mod rtl_tests {
    use super::block_rtl;

    use crate::model::{Align, Block, BlockKind, RichText};

    #[test]
    fn block_rtl_detects_rtl_text_and_containers() {
        let ar = Block::new(BlockKind::Text, RichText::plain("مرحبا بالعالم"));
        let en = Block::new(BlockKind::Text, RichText::plain("Hello world"));
        assert!(block_rtl(&ar));
        assert!(!block_rtl(&en));
        let mut centered = ar.clone();
        centered.align = Align::Center;
        assert!(!block_rtl(&centered));
        let mut quote = Block::new(BlockKind::Quote, RichText::default());
        quote.children.push(ar.clone());
        assert!(block_rtl(&quote));
        let mut callout = Block::new(
            BlockKind::Callout { emoji: "💡".into(), bg: None, border: None, text_color: None, md: None },
            RichText::default(),
        );
        callout.children.push(en);
        assert!(!block_rtl(&callout));
    }
}
