//! Drawing the page: its rows, its margins and what floats over them.

use crate::editor::block::{Env, R, TEXT_PLACEHOLDER, block_rtl};
use crate::editor::code_block::code_rows;
use crate::editor::core;
use crate::editor::core::Unit;
use crate::editor::drag::motion::Shift;
use crate::editor::drag::place::Flow;
use crate::editor::reveal::Reveal;
use crate::editor::rows::{Item, flattens};
use crate::editor::view::{Editor, Menu};
use crate::model::{BlockId, BlockKind};
use crate::theme;
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// State computed once per frame and shared by every list item.
#[derive(Default)]
pub(super) struct Frame {
    /// `core.generation` that `units` / `eqnos` were computed at.
    generation: Option<u64>,
    units: Rc<std::cell::OnceCell<Vec<Unit>>>,
    pub(crate) eqnos: Rc<HashMap<BlockId, u32>>,
    selected: Rc<HashSet<BlockId>>,
    /// The block selection `selected` was computed for.
    sel: Option<core::BlockSel>,
    focused: bool,
}

impl Editor {
    /// Fill and radius of selected blocks: `.block.hovered` while the handle
    /// menu is open, else `.selected-mask`.
    pub(super) fn block_tint(&self) -> (Hsla, f32) {
        if matches!(self.menu, Some(Menu::Block { .. } | Menu::Add { .. })) {
            (Theme::block_hover(), 8.)
        } else {
            (Theme::block_selected(), 6.)
        }
    }
}

/// Room over the first line, for the handles and a table's bar.
const HEADER_TOP: f32 = 28.;

/// The document-wide `katexEqnNo` counter at each block with equations.
pub(crate) fn equation_numbers(doc: &crate::model::Document) -> HashMap<BlockId, u32> {
    let mut out = HashMap::new();
    let mut n = 0;
    doc.for_each_block(|b| {
        if !b.text.text.contains('\u{fffc}') {
            return;
        }
        let mut here = 0;
        for (r, m) in b.text.spans() {
            if let Some(src) = m.inline.as_ref().and_then(crate::model::Inline::equation) {
                here += crate::rich_text::math::numbers_in(src) * (r.len() / 3) as u32;
            }
        }
        if here > 0 || n > 0 {
            out.insert(b.id, n);
        }
        n += here;
    });
    out
}

pub(super) const TOP: Env = Env {
    depth: 0,
    cell: false,
    color: None,
    in_callout: false,
    root: true,
    row: false,
    quote: false,
    width: 0.,
    nowrap: false,
};

impl Editor {
    fn render_item(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.items.get(ix).cloned() else { return div().into_any_element() };
        self.tables.row_at(ix);
        if let Item::Block { path, .. } = &item {
            let mut list = self.core.doc.blocks.as_slice();
            let mut b = None;
            for &i in path {
                b = list.get(i);
                list = b.map_or(&[][..], |b| b.children.as_slice());
            }
            if let Some(&top) = path.first() {
                let r = self.rendered_top.get().map_or((top, top), |(a, z)| (a.min(top), z.max(top)));
                self.rendered_top.set(Some(r));
            }
            let found = b.map(super::caption::captions_in).unwrap_or_default();
            if !found.is_empty() {
                self.ensure_captions(found, window, cx);
            }
        }
        let mut r = R {
            ed: self,
            units: self.frame.units.clone(),
            eqnos: self.frame.eqnos.clone(),
            focused: self.frame.focused,
            selected: self.frame.selected.clone(),
            targets: RefCell::new(vec![]),
            flat: None,
            cache: self.cache.clone(),
            bounds: self.block_bounds.clone(),
            ghost: false,
        };
        let content = match item {
            Item::Header => div().relative().pt(px(HEADER_TOP)).children(self.props_el(cx)).into_any_element(),
            Item::Block { path, gap } => {
                let Some((&bi, outer)) = path.split_last() else { return div().into_any_element() };
                let mut list = self.core.doc.blocks.as_slice();
                // Depth of the outermost selected ancestor, whose highlight
                // spans its children's rows too.
                let mut sel_depth = None;
                // Rows of a dragged block's subtree go with it.
                let mut dimmed = false;
                // A dropped block gliding in takes the rows under it along.
                let mut glide = None;
                // Ancestors whose background spans this row.
                let mut bgs = vec![];
                let mut indents = vec![(0usize, 0usize)];
                for (d, &i) in outer.iter().enumerate() {
                    let Some(b) = list.get(i) else { return div().into_any_element() };
                    let (l, rt) = *indents.last().unwrap();
                    indents.push(if block_rtl(b) { (l, rt + 1) } else { (l + 1, rt) });
                    if sel_depth.is_none() && r.selected.contains(&b.id) {
                        sel_depth = Some(d);
                    }
                    if let Some(fill) = b.bg.as_ref().filter(|_| b.kind.takes_bg()).and_then(|c| theme::block_bg(&c.0))
                    {
                        bgs.push((d, fill));
                    }
                    dimmed |= self.is_dragged(b.id);
                    if glide.is_none() && self.gliding(b.id) {
                        glide = Some(b.id);
                    }
                    list = &b.children;
                }
                let Some(b) = list.get(bi) else { return div().into_any_element() };
                let depth = outer.len();
                let (ltr_d, rtl_d) = indents[depth];
                r.flat = flattens(b).then_some(b.id);
                let ends = |d: usize| !matches!(self.items.get(ix + 1), Some(Item::Block { path: next, .. }) if next.starts_with(&path[..=d]));
                let last = sel_depth.is_some_and(ends);
                let shift = self.drawn_shift(Flow::Rows, ix, glide.unwrap_or(b.id));
                let row = div()
                    .relative()
                    .pt(px(gap))
                    .pl(px(25. * ltr_d as f32))
                    .when(rtl_d > 0, |d| d.pr(px(25. * rtl_d as f32)))
                    .when(dimmed, |d| d.opacity(0.))
                    .children(bgs.into_iter().map(|(d, fill)| {
                        let (bl, br) = indents[d];
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(25. * bl as f32 - 2.))
                            .right(px(25. * br as f32 - 2.))
                            .when(ends(d), |e| e.rounded_b(px(3.)))
                            .bg(fill)
                    }))
                    .child(r.block(
                        b,
                        list,
                        bi,
                        Env { depth, root: depth == 0, width: self.layout.content - 25. * depth as f32, ..TOP },
                        cx,
                    ))
                    .when_some(sel_depth, |d, sd| {
                        let (sl, sr) = indents[sd];
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(25. * sl as f32 - 2.))
                                .right(px(25. * sr as f32 - 2.))
                                .when(last, |d| d.rounded_b(px(self.block_tint().1)))
                                .bg(self.block_tint().0),
                        )
                    });
                if self.drag_fx_moving() {
                    window.request_animation_frame();
                }
                Shift::wrap(row, shift)
            }
            Item::Below => div()
                .id("below")
                .w_full()
                .child(div().h(px(self.below_h)).w_full().relative())
                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_click_below))
                .into_any_element(),
        };
        let targets = r.targets.into_inner();
        self.handle_targets.extend(targets);
        // the paragraphs this row asked to have checked
        self.spell_kick(cx);
        let a = self.item_opacity(ix);
        let top = self.tables.row_top.clone();
        // The column is `content` wide, not what the margins leave of the row: the margins come
        // from the pane's width as last drawn, so while the window is resized every other frame's
        // column was narrower by the step, and a paragraph that only just fits wrapped differently
        // in it, its second line flickering. A page narrower than the pane now keeps its width and
        // lags a frame behind by its centring alone (a pane's share of a resize is not known
        // before it is laid out: a split takes part of it).
        let padded = div()
            .w_full()
            .when(a < 1., |d| d.opacity(a))
            .when(matches!(self.items.get(ix), Some(Item::Block { .. })), |d| {
                d.child(canvas(move |b, _, _| top.set(Some(b.top())), |_, _, _, _| {}).absolute().top_0().left_0())
            })
            .child(div().ml(px(self.layout.ml)).w(px(self.layout.content)).child(content));
        padded.into_any_element()
    }

    fn render_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_crop(window, cx);
        self.tick_image_ui(window, cx);
        self.tick_props_ui(window, cx);
        // Overlays are positioned from last frame's layout, so build them
        // before the caches are reset for this frame.
        let overlays = self.render_overlays(window, cx);
        let lightbox = self.lightbox_el(window, cx);
        let probes = std::mem::take(&mut *self.probes.borrow_mut());
        let origin0 = self.content_origin.get();
        // the marquee's box: the blocks' selected fill, edged.
        let marquee = self.marquee_box().map(|b| {
            let o = self.rel(b.origin);
            div()
                .absolute()
                .left(o.x)
                .top(o.y)
                .w(b.size.width)
                .h(b.size.height)
                .rounded(px(2.))
                .bg(Theme::block_selected().opacity(0.5))
                .border_1()
                .border_color(Theme::block_selected())
        });
        let find_box = self.find_box(window, cx);
        self.caret_glide.frame();
        if std::mem::take(&mut self.autoscroll) && self.reveal.is_none() {
            self.reveal = Some((Reveal::Caret, 0));
        }
        // Typewriter mode: a page resized under a
        // centred caret keeps its line in the middle, at once.
        let size = window.viewport_size();
        if self.tw_size.replace(size).is_some_and(|was| was != size)
            && self.tw_centred
            && self.typewriter_on()
            && self.reveal.is_none()
        {
            self.reveal = Some((Reveal::Caret, 0));
        }
        // The handle floats above everything (deferred), so the page viewport
        // doesn't clip it: hide it once its block's top scrolls out of view.
        let viewport = self.list.viewport_bounds();
        self.hover_clipped = self.hover.and_then(|id| self.block_bounds.borrow().get(&id).copied()).is_some_and(|b| {
            // under the floating outline: the handle would be drawn over the panel
            let reach = Bounds::from_corners(point(b.left() - px(62.), b.top()), point(b.left(), b.top() + px(26.)));
            b.top() < viewport.top()
                || b.top() + px(26.) > viewport.bottom()
                || self.cat_rect.get().is_some_and(|c| c.intersects(&reach))
        });
        self.code_rows = code_rows(&self.cache.borrow());
        // Sets the margins `sync_items` keys on.
        self.update_catalogue(window, cx);
        let catalogue = self.render_catalogue(window, cx);
        // Reads last frame's bar segments.
        self.table_autoscroll(window);
        self.block_autoscroll(window);
        self.tick_drag_fx(window);
        self.text_autoscroll(window, cx);
        self.tick_drop_flash(window);
        if let Some((_, t0)) = self.fold_anim {
            if t0.elapsed().as_secs_f32() >= 0.2 {
                self.fold_anim = None;
            }
            window.request_animation_frame();
        }
        self.cache.borrow_mut().clear();
        self.block_bounds.borrow_mut().clear();
        self.rendered_top.set(None);
        self.tables.geo.borrow_mut().clear();
        self.tables.page = (
            self.list.logical_scroll_top(),
            f32::from(self.list.viewport_bounds().size.height).max(f32::from(window.viewport_size().height)),
        );
        self.tables.row_top.set(None);
        self.tables.stuck.borrow_mut().clear();
        self.img.boxes.borrow_mut().clear();

        let focused = self.focus.is_focused(window);
        // The which-key card goes when the note or the window loses the focus: it does not wait to come back.
        let active = window.is_window_active();
        if (!focused || (self.which_key.2 && !active)) && (self.which_key.0 || self.which_key.1.is_some()) {
            self.which_key.0 = false;
            self.which_key.1 = None;
        }
        self.which_key.2 = active;
        self.below_h = self.below_height();
        self.sync_items(focused);
        self.sync_lit();
        let generation = self.core.generation;
        // Typing keeps the units (the blocks are the same), and the formula numbers unless a formula's block was typed in.
        let same = self.same_blocks_since(self.frame.generation);
        let units = if same { self.frame.units.clone() } else { Rc::default() };
        let eqnos = if self.plain_since(self.frame.generation) {
            self.frame.eqnos.clone()
        } else {
            Rc::new(equation_numbers(&self.core.doc))
        };
        // Walking a long document for the selected blocks costs ~10ms
        // (1M chars): only when the selection or the blocks changed.
        let selected = match same && self.frame.sel == self.core.block_sel {
            true => self.frame.selected.clone(),
            false => Rc::new(self.core.block_sel_ids().into_iter().collect()),
        };
        self.frame = Frame { generation: Some(generation), units, eqnos, selected, sel: self.core.block_sel, focused };
        // Filled in as the list renders its visible items.
        self.handle_targets.clear();

        let entity = cx.entity();
        let focus = self.focus.clone();
        let dragging = self.dragging;
        let table_dragging = self.tables.drag.is_some();
        let table_overlay = self.table_drag_overlay();
        let block_dragging = self.block_drag.is_some();
        let block_overlay = self.block_drag_overlay(cx);
        let image_dragging = self.resizing_image() || self.crop_dragging();
        let image_layer = self.image_drag_layer();
        let file_line = self.file_drop_line();
        let pointer_hidden = self.pointer_hidden;
        let read_only = self.read_only;
        let takes_text = !read_only && self.vim_accepts_text();
        let ime_off = focused && self.vim_wants_ime_off();
        let vim_keys = !read_only && !takes_text;
        let vim_corner = (focused && self.vim_enabled()).then(|| {
            div()
                .absolute()
                .bottom(px(12.))
                .right(px(34.))
                .flex()
                .flex_col()
                .items_end()
                .gap(px(6.))
                .children(self.render_which_key())
                .children(self.render_vim_badge())
        });
        let flash = self.render_flash_overlay(cx);
        let origin = self.content_origin.clone();
        let pane0 = self.pane_size();
        let links = entity.clone();
        let root_canvas = canvas(
            move |b, window, cx| {
                origin.set(b.origin);
                // Only now have the page's text elements filled this frame's layout cache.
                links
                    .read(cx)
                    .pointer_rects()
                    .into_iter()
                    .map(|r| window.insert_hitbox(r, HitboxBehavior::Normal))
                    .collect::<Vec<_>>()
            },
            move |bounds, link_hitboxes, window, cx| {
                if takes_text {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                }
                window.set_ime_active(!(ime_off && window.is_window_active()));
                // Links point (`cursor: pointer`).
                for h in &link_hitboxes {
                    window.set_cursor_style(CursorStyle::PointingHand, h);
                }
                {
                    let ed = entity.read(cx);
                    let stale = ed.content_origin.get() != origin0
                        || bounds.size != pane0
                        || probes.iter().any(|(p, v)| ed.probe(*p) != *v)
                        || code_rows(&ed.cache.borrow()) != ed.code_rows;
                    if stale {
                        // Painting: `refresh` would be dropped.
                        let e = entity.clone();
                        window.on_next_frame(move |_, cx| e.update(cx, |_, cx| cx.notify()));
                    }
                }
                if pointer_hidden {
                    cx.hide_cursor_until_mouse_moves();
                    let e = entity.clone();
                    window.on_mouse_event(move |_: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| {
                                ed.pointer_hidden = false;
                                cx.notify();
                            });
                        }
                    });
                }
                if dragging {
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| match ev.pressed_button {
                                Some(MouseButton::Left) => ed.drag_to(ev.position, cx),
                                // The button went up somewhere we didn't see.
                                _ => ed.end_drag(None, cx),
                            });
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| ed.end_drag(Some(ev.position), cx));
                        }
                    });
                }
                if table_dragging {
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| {
                                ed.table_drag_move(
                                    ev.position,
                                    ev.pressed_button == Some(MouseButton::Left),
                                    window,
                                    cx,
                                )
                            });
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| ed.end_table_drag(window, cx));
                        }
                    });
                }
                if block_dragging {
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| {
                                ed.block_drag_move(
                                    ev.position,
                                    ev.pressed_button == Some(MouseButton::Left),
                                    window,
                                    cx,
                                )
                            });
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| ed.end_block_drag(Some(ev.position), window, cx));
                        }
                    });
                }
                if image_dragging {
                    // The handle or crop box keeps following the pointer
                    // outside the page.
                    let e = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| match ev.pressed_button {
                                Some(MouseButton::Left) if ed.resizing_image() => ed.resize_to(ev.position.x, cx),
                                Some(MouseButton::Left) => ed.crop_drag_to(ev.position, ev.modifiers.shift, cx),
                                _ => {
                                    ed.end_resize(cx);
                                    ed.end_crop_drag(cx);
                                }
                            });
                        }
                    });
                    let e = entity.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            e.update(cx, |ed, cx| {
                                ed.end_resize(cx);
                                ed.end_crop_drag(cx);
                            });
                        }
                    });
                }
                entity.update(cx, |ed, cx| {
                    ed.start_downloads(cx);
                    // A notify during the draw is dropped (even a deferred
                    // one); send it from a task, after the frame.
                    if ed.update_active() {
                        cx.spawn(async |this, cx| this.update(cx, |_, cx| cx.notify())).detach();
                    }
                    ed.apply_reveal(window);
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let root = div()
            .key_context(if read_only {
                "EditorRO"
            } else if vim_keys {
                "EditorVim"
            } else {
                "Editor"
            })
            .on_key_down(cx.listener(|ed, ev: &KeyDownEvent, window, cx| {
                if ed.read_only {
                    if ed.focus.is_focused(window) {
                        ed.read_only_key(ev, cx);
                    }
                } else {
                    ed.handle_vim_key(ev, window, cx);
                }
            }))
            .track_focus(&self.focus)
            .size_full()
            .relative()
            // No fill of its own: the note panel behind it is white and rounded.
            .font_family(theme::UI_FONT)
            .text_color(Theme::text())
            .on_mouse_move(cx.listener(Self::on_hover_move))
            .on_modifiers_changed(
                cx.listener(|ed, ev: &ModifiersChangedEvent, _, cx| ed.link_modifiers(&ev.modifiers, cx)),
            )
            .on_scroll(cx.listener(|ed, _: &ScrollEvent, _, _| ed.wheel_stops_glide()))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|ed, ev: &MouseUpEvent, window, cx| {
                    if ed.finish_multi() {
                        return cx.notify();
                    }
                    ed.end_resize(cx);
                    ed.end_crop_drag(cx);
                    ed.end_table_drag(window, cx);
                    ed.end_block_drag(Some(ev.position), window, cx);
                    ed.gap_release(ev.position, window, cx);
                    ed.end_drag(Some(ev.position), cx);
                    ed.brush_release(window, cx);
                }),
            );
        self.register_actions(root, cx)
            .id("editor-document")
            .role(accesskit::Role::MultilineTextInput)
            .aria_label(self.options.label.clone())
            .a11y_synthetic_children({
                let (text, selection, is_read_only) = (self.spoken_text(window), self.core.sel, self.read_only);
                move |builder| {
                    if let Some(text) = text {
                        text.push(selection, builder);
                    }
                    if is_read_only {
                        builder.parent_node().set_read_only();
                    }
                }
            })
            .on_a11y_action(accesskit::Action::SetTextSelection, {
                let editor = cx.weak_entity();
                move |data, window, cx| {
                    // Nothing to select in an editor that is gone.
                    _ = editor.update(cx, |this, cx| this.select_spoken(data, window, cx));
                }
            })
            .child(
                div()
                    .id("editor-page")
                    .size_full()
                    // The note's own labels (list numbers, captions) keep the
                    // platform face; the menus over it follow interface font.
                    .font_family(theme::UI_FONT)
                    .cursor(CursorStyle::IBeam)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_click))
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::middle_down))
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|e, _: &MouseUpEvent, _, cx| {
                            if e.finish_multi() {
                                cx.notify();
                            }
                        }),
                    )
                    // Off the page (out of the window too): no move
                    // reaches the editor, so the handle would stay where the pointer last was.
                    .on_hover(cx.listener(|ed, on: &bool, window, cx| {
                        if !*on {
                            ed.hover_left(window.mouse_position(), cx)
                        }
                    }))
                    .on_drag_move(cx.listener(Self::file_drag_move))
                    .on_drop(cx.listener(Self::drop_files))
                    .child(list(self.list.clone(), cx.processor(Self::render_item)).size_full()),
            )
            .children(self.options.edges.map(|edges| edges(&self.list, cx)))
            .child(self.page_scrollbar())
            .children(file_line)
            .children(catalogue)
            .children(overlays)
            .children(table_overlay)
            .children(block_overlay)
            .children(image_layer)
            .children(flash)
            .children(vim_corner)
            .children(marquee)
            .children(find_box)
            .children(lightbox)
            .child(root_canvas)
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_whole(window, cx)
    }
}

impl Editor {
    fn render_whole(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.take_back_keyboard(window, cx);
        if !self.core.extra.is_empty() && !self.multi_allowed() {
            self.core.extra.clear();
        }
        // Which caption (if any) is being typed in this frame. Captions that
        // are not focused render their inline formulas instead of the source.
        let editing =
            self.captions.iter().find(|(_, (f, _))| f.read(cx).focus_handle(cx).is_focused(window)).map(|(id, _)| *id);
        self.caption_editing = (!self.read_only).then_some(editing).flatten();
        // Add caption's line closes once its field has had the caret and lost it (empty: it takes no room again).
        if let Some((o, seen)) = self.tables.caption_open {
            if editing == Some(o) {
                self.tables.caption_open = Some((o, true))
            } else if seen {
                self.tables.caption_open = None
            }
        }
        let el = self.render_editor(window, cx).into_any_element();
        // tools/perf: the first document drawn, and the first with the caret in it (ready to type)
        if fdl_core::perf::on() {
            fdl_core::perf::first("editor.drawn");
            if self.focus.is_focused(window) {
                fdl_core::perf::first("editor.typeable")
            }
        }
        el
    }
}

pub(super) fn block_placeholder(
    kind: &BlockKind,
    empty: bool,
    cell: bool,
    read_only: bool,
    show_text_hint: bool,
) -> Option<SharedString> {
    match *kind {
        // Table cells never show the hint (only the caret does); read-only views cannot insert.
        BlockKind::Text if !cell && !read_only && show_text_hint => Some(TEXT_PLACEHOLDER.into()),
        // Empty headings always show "H1"…"H9", focused or not.
        BlockKind::Heading { level, .. } if empty => Some(format!("H{level}").into()),
        _ => None,
    }
}

#[cfg(test)]
mod rtl_tests {
    use super::block_placeholder;
    use crate::editor::block::TEXT_PLACEHOLDER;
    use crate::model::BlockKind;

    #[test]
    fn text_placeholder_hidden_when_read_only() {
        assert_eq!(block_placeholder(&BlockKind::Text, true, false, false, true).as_deref(), Some(TEXT_PLACEHOLDER));
        assert_eq!(block_placeholder(&BlockKind::Text, true, false, true, true), None);
        assert_eq!(block_placeholder(&BlockKind::Text, true, true, false, true), None);
        assert_eq!(block_placeholder(&BlockKind::Text, true, false, false, false), None);
        assert_eq!(
            block_placeholder(&BlockKind::Heading { level: 2, seq_auto: false }, true, false, true, true).as_deref(),
            Some("H2")
        );
    }
}
