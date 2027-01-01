//! Vim editing mode (the preferences, off by default): the editor's side of
//! `fdl_core::editor::vim` — key dispatch, `j`/`k` by laid-out rows, Flash's
//! labels, the mode badge and the which-key card. The state machine edits only
//! through `Core`; each consumed key ends in `Editor::changed()` as other edits do.
//! Written for quiet.md by zhaohang1205. ⌘⇧J turns it on and off.

use super::core::{Pos, Selection};
use super::view::Editor;
use crate::design::{self, color, geo};
use crate::model::{BlockId, RichText};
use fdl_core::editor::vim::{FlashKeyResult, Operator, PendingPrefix, VimKey, VimMode, VimViewCmd};
use gpui::*;
use std::ops::Range;

actions!(workspace, [ToggleVim]);

/// How long a pending key (d, c, g, f, [, s…) waits before its which-key card shows: one who
/// types on never sees it; the mode badge shows the keys at once (`NORMAL · 2d`).
const WHICH_KEY_DELAY: std::time::Duration = std::time::Duration::from_millis(1000);
/// The space leader is a menu one looks for: its card comes sooner.
const WHICH_KEY_DELAY_SPACE: std::time::Duration = std::time::Duration::from_millis(400);

/// The which-key card's delay for what waits for a key (Flash, a prefix, an operator).
fn which_key_delay(flash: bool, prefix: Option<PendingPrefix>, op: Option<Operator>) -> Option<std::time::Duration> {
    if prefix == Some(PendingPrefix::Space) {
        return Some(WHICH_KEY_DELAY_SPACE);
    }
    (flash || prefix.is_some() || op.is_some()).then_some(WHICH_KEY_DELAY)
}

/// The column `j` / `k` keep after a key (Vim's curswant): theirs while they move, none once
/// anything else moves the caret (the next `j` / `k` takes it from where the caret is), the
/// line's end after `$`.
fn sticky_goal(goal: Option<Pixels>, vertical: bool, moved: bool, dollar: bool) -> Option<Pixels> {
    if vertical {
        goal
    } else if dollar {
        Some(px(1.0e6))
    } else if moved {
        None
    } else {
        goal
    }
}

impl Editor {
    pub(crate) fn vim_enabled(&self) -> bool {
        crate::prefs::vim() && !self.read_only
    }
    /// Commands are Latin letters: an input method stays out of them.
    pub(super) fn vim_wants_ime_off(&self) -> bool {
        self.vim_enabled() && !self.vim_accepts_text() && !self.vim_overlay_busy()
    }

    /// The platform input handler is registered (typing reaches `replace_text_in_range`): off Vim,
    /// or in Insert. Elsewhere letters are commands and arrive as key-downs.
    pub(super) fn vim_accepts_text(&self) -> bool {
        !self.vim_enabled() || (self.vim.mode == VimMode::Insert && !self.vim.flash.active)
    }

    pub(super) fn vim_block_caret(&self) -> bool {
        self.vim_enabled() && (self.vim.mode != VimMode::Insert || self.vim.flash.active)
    }

    pub(super) fn vim_in_visual(&self) -> bool {
        self.vim_enabled() && !self.vim.flash.active && self.vim.is_visual()
    }

    pub(super) fn vim_visual_range_in(&self, id: BlockId, units: &[super::core::Unit]) -> Option<Range<usize>> {
        self.vim_in_visual().then(|| self.vim.visual_range_in(&self.core, id, units)).flatten()
    }

    /// A mouse selection ended: a range is Visual, a click leaves Visual for Normal; in Insert a
    /// click begins a new undo step (and what `.` repeats).
    pub(super) fn vim_after_pointer(&mut self) {
        if !self.vim_enabled() {
            return;
        }
        if self.vim.mode == VimMode::Insert {
            return self.vim.insert_moved(&mut self.core);
        }
        if !self.core.sel.is_collapsed() && !self.core.in_block_mode() {
            if self.vim.mode == VimMode::Normal {
                self.vim.mode = VimMode::VisualChar;
            }
        } else {
            self.vim.enter_normal(&mut self.core);
        }
    }

    /// Esc during composition: what the input method had not committed goes.
    pub(super) fn discard_marked(&mut self) {
        if let Some((b, r)) = self.marked.take() {
            self.core.replace_in_block(b, r.clone(), "");
            self.core.sel = Selection::caret(Pos::new(b, r.start));
        }
    }

    /// Something in front of the text takes the keys (a menu, the find bar, a dialog).
    pub(super) fn vim_overlay_busy(&self) -> bool {
        self.cropping() || self.slash.is_some() || self.mention.is_some() || self.menu.is_some() || self.find.is_some()
    }

    pub(super) fn handle_vim_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.vim_enabled()
            || !self.focus.is_focused(window)
            || self.vim_overlay_busy()
            || self.core.in_block_mode()
            || self.core.cell_sel.is_some()
        {
            return;
        }
        let ks = &ev.keystroke;
        let esc = ks.key == "escape" || (ks.modifiers.control && ks.key == "[");
        if self.marked.is_some() && self.vim.mode == VimMode::Insert && esc {
            self.discard_marked();
            self.vim.enter_normal(&mut self.core);
            cx.stop_propagation();
            self.time_which_key(cx);
            return self.changed(window, cx);
        }
        // ⌘ (Ctrl's shortcuts off the Mac stay Vim's: ⌃R, ⌃D…), ⌥ and composition keep their own way.
        if ks.modifiers.platform || ks.modifiers.alt || ks.modifiers.function || self.marked.is_some() {
            return;
        }
        let Some(vk) = to_vim_key(ks) else { return };
        if self.run_vim_key(vk, window, cx) {
            cx.stop_propagation();
            self.time_which_key(cx);
        }
    }

    /// ⌃R ⌃D ⌃U ⌃O ⌃I, bound in "EditorVim" (keymap.rs) so the window's keys don't take them.
    pub(super) fn vim_ctrl(&mut self, c: char, window: &mut Window, cx: &mut Context<Self>) {
        if !self.vim_enabled() || self.vim_overlay_busy() || !self.run_vim_key(VimKey::ctrl_char(c), window, cx) {
            cx.propagate();
        } else {
            self.time_which_key(cx);
        }
    }

    /// One key through the state machine; false when Vim leaves it alone.
    fn run_vim_key(&mut self, vk: VimKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.vim.flash.active {
            match self.vim.handle_flash_key(&mut self.core, &vk) {
                FlashKeyResult::Ignored => return false,
                FlashKeyResult::Stay | FlashKeyResult::Cancelled => cx.notify(),
                FlashKeyResult::Refresh => {
                    self.refresh_flash_targets();
                    cx.notify();
                }
                FlashKeyResult::Jumped { changed } => {
                    self.goal_x = None;
                    if changed { self.changed(window, cx) } else { cx.notify() }
                }
            }
            return true;
        }
        let (before, dollar) = (self.core.sel.head, vk.ch == Some('$') && !vk.ctrl);
        let is_undo = vk.ch == Some(if vk.ctrl { 'r' } else { 'u' });
        let at_undo = is_undo.then(|| self.at_caret());
        let outcome = self.vim.handle_key(&mut self.core, vk);
        if !outcome.consumed {
            return false;
        }
        let vertical = matches!(outcome.view_cmd, Some(VimViewCmd::MoveVertical { .. } | VimViewCmd::HalfPage { .. }));
        let goal = sticky_goal(self.goal_x, vertical, self.core.sel.head != before, dollar);
        if goal != self.goal_x {
            self.goal_x = goal;
            self.caret_row_end = None;
        }
        let Some(cmd) = outcome.view_cmd else {
            if outcome.changed {
                self.toolbar_hidden = true;
                match at_undo {
                    Some(before) => self.went_through_history(before, window, cx),
                    None => self.changed(window, cx),
                }
            } else {
                cx.notify();
            }
            return true;
        };
        match cmd {
            VimViewCmd::MoveVertical { count, down, extend } => self.vim_rows(count.max(1), down, extend, window, cx),
            VimViewCmd::HalfPage { down } => {
                let rows = ((f32::from(self.list.viewport_bounds().size.height) / 28.) * 0.5).round().max(4.) as usize;
                let extend = self.vim.is_visual();
                self.vim_rows(rows, down, extend, window, cx);
            }
            VimViewCmd::OpenFind => self.open_find(false, window, cx),
            VimViewCmd::FindNext(forward) => {
                if self.find.is_some() {
                    self.step_find(forward, window, cx);
                } else if let Some((id, r)) = self.find_last_query(forward, cx) {
                    self.core.sel = Selection::caret(Pos::new(id, r.start));
                    self.vim.clamp_normal_caret(&mut self.core);
                    self.changed(window, cx);
                }
            }
            VimViewCmd::StartFlash => {
                self.refresh_flash_targets();
                cx.notify();
            }
            // Keys for quiet.md's own window.
            VimViewCmd::JumpHistory { .. }
            | VimViewCmd::OpenBufferSwitcher
            | VimViewCmd::ToggleSidebar
            | VimViewCmd::ToggleShortcuts => {}
            VimViewCmd::ToggleCatalogue => {
                let on = !self.cat_pinned;
                self.set_cat_pinned(on, cx);
            }
        }
        true
    }

    /// `j` / `k` (and ⌃D / ⌃U): `rows` laid-out rows, the caret kept on a character.
    fn vim_rows(&mut self, rows: usize, down: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        for _ in 0..rows {
            self.move_v_vim(down, extend);
        }
        self.vim.post_vertical_move(&mut self.core);
        self.toolbar_hidden = true;
        self.changed(window, cx);
    }

    /// `n` / `N` after the find bar closed: the next match of what it last looked for.
    fn find_last_query(&self, forward: bool, cx: &App) -> Option<(BlockId, Range<usize>)> {
        let q = self.find_field.read(cx).text.clone();
        if q.is_empty() {
            return None;
        }
        let units = self.core.units();
        let matches: Vec<(BlockId, Range<usize>)> = units
            .iter()
            .filter(|u| u.text)
            .filter_map(|u| self.core.text_of(u.id).map(|t| (u.id, super::find::find_in(t, &q))))
            .flat_map(|(id, rs)| rs.into_iter().map(move |r| (id, r)))
            .collect();
        let order = |id: BlockId| units.iter().position(|u| u.id == id).unwrap_or(usize::MAX);
        let h = self.core.sel.head;
        let cur = (order(h.block), h.offset);
        if forward {
            matches.iter().find(|(id, r)| (order(*id), r.start) > cur).or_else(|| matches.first()).cloned()
        } else {
            matches.iter().rfind(|(id, r)| (order(*id), r.start) < cur).or_else(|| matches.last()).cloned()
        }
    }

    /// Flash's targets among the rows in view.
    fn refresh_flash_targets(&mut self) {
        let viewport = self.list.viewport_bounds();
        let cache = self.cache.borrow();
        let mut visible: Vec<(BlockId, &RichText, Range<usize>)> = vec![];
        for u in self.core.units().into_iter().filter(|u| u.text) {
            let (Some(rt), Some(l)) = (self.core.text_of(u.id), cache.get(&u.id)) else { continue };
            if l.bounds.bottom() < viewport.top() || l.bounds.top() > viewport.bottom() {
                continue;
            }
            let (mut a, mut b) = (usize::MAX, 0);
            for r in &l.rows {
                let top = l.bounds.top() + r.y + r.base_dy;
                if top + l.line_height >= viewport.top() && top <= viewport.bottom() {
                    a = a.min(r.range.start);
                    b = b.max(r.range.end);
                }
            }
            if a <= b && b <= rt.len() {
                visible.push((u.id, rt, a..b));
            }
        }
        let caret = self.core.sel.head;
        self.vim.update_flash(&visible, caret);
    }

    /// Flash: each target tinted as a selection, its label in a `primary` chip just after it.
    pub(super) fn render_flash_overlay(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.vim_enabled() || !self.vim.flash.active || self.vim.flash.targets.is_empty() {
            return None;
        }
        let targets = self.vim.flash.targets.clone();
        let entity = cx.entity();
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, cx| {
                    let items: Vec<_> = {
                        let cache = entity.read(cx).cache.borrow();
                        targets
                            .iter()
                            .filter_map(|t| {
                                let l = cache.get(&t.block)?;
                                Some((
                                    l.rects_for(t.range.clone()),
                                    l.position_for(t.range.end),
                                    l.line_height,
                                    t.label.clone(),
                                ))
                            })
                            .collect()
                    };
                    let mut font = window.text_style().font();
                    font.family = crate::theme::MONO_FONT.into();
                    font.weight = FontWeight::MEDIUM;
                    let (fs, h) = (px(geo().text_xs), px(16.));
                    for (rects, p, lh, label) in items {
                        for r in rects {
                            window.paint_quad(fill(r, crate::theme::Theme::selection()));
                        }
                        let run = TextRun {
                            len: label.len(),
                            font: font.clone(),
                            color: color::primary_foreground(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let line = window.text_system().shape_line(label.into(), fs, &[run], None);
                        let w = (line.width + px(8.)).max(px(16.));
                        let top = p.y + (lh - h) / 2.;
                        window.paint_quad(
                            fill(Bounds::new(point(p.x, top), size(w, h)), color::primary())
                                .corner_radii(px(geo().menu_row_r)),
                        );
                        let _ = line.paint(
                            point(p.x + (w - line.width) / 2., top + (h - fs) / 2. - px(1.)),
                            h,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                },
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        )
    }

    /// What is pending: the which-key card's delay, `None` when nothing waits for a key.
    fn which_key_wait(&self) -> Option<std::time::Duration> {
        if !self.vim_enabled() {
            return None;
        }
        which_key_delay(self.vim.flash.active, self.vim.pending_prefix, self.vim.pending_op)
    }

    /// After each Vim key: the card goes, and comes back only if that key is still pending once
    /// its delay has passed without another.
    fn time_which_key(&mut self, cx: &mut Context<Self>) {
        let was = self.which_key.0;
        (self.which_key.0, self.which_key.1) = (false, None);
        if let Some(wait) = self.which_key_wait() {
            self.which_key.1 = Some(cx.spawn(async move |e, cx| {
                cx.background_executor().timer(wait).await;
                let _ = e.update(cx, |e, cx| {
                    if e.which_key_wait().is_some() {
                        e.which_key.0 = true;
                        cx.notify();
                    }
                });
            }));
        }
        if was {
            cx.notify();
        }
    }

    /// The mode at the note's bottom right: an outline badge in Normal, a filled one in the others.
    pub(super) fn render_vim_badge(&self) -> Option<AnyElement> {
        if !self.vim_enabled() {
            return None;
        }
        let text = self.vim.mode_badge_text();
        Some(
            if self.vim.flash.active || self.vim.mode != VimMode::Normal {
                design::Badge::primary(text)
            } else {
                design::Badge::outline(text)
            }
            .into_any_element(),
        )
    }

    /// What the pending key goes on with (a which-key card): a popover of rows, keys on the right.
    pub(super) fn render_which_key(&self) -> Option<AnyElement> {
        if !self.which_key.0 || self.which_key_wait().is_none() {
            return None;
        }
        let (title, items): (&str, Vec<(&str, &str)>) = if self.vim.flash.active {
            ("Flash jump", vec![("Type to narrow", "a–z"), ("Press a label to jump", "label"), ("Cancel", "Esc")])
        } else if let Some(p) = self.vim.pending_prefix {
            match p {
                PendingPrefix::Space => (
                    "Space",
                    vec![
                        ("Search documents", "b"),
                        ("Show / hide outline", "o"),
                        ("Show / hide sidebar", "e"),
                        ("Show shortcuts", "?"),
                    ],
                ),
                PendingPrefix::G => ("g", vec![("Document start", "g")]),
                PendingPrefix::Bracket { next } => (
                    if next { "]" } else { "[" },
                    vec![(
                        if next { "Next heading" } else { "Previous heading" },
                        if next { "h / ]" } else { "h / [" },
                    )],
                ),
                PendingPrefix::TextObj { inner } => (
                    if inner { "Inner · i" } else { "Around · a" },
                    vec![("Word", "w / W"), ("Quotes", "\" ' `"), ("Brackets", "( [ { <")],
                ),
                PendingPrefix::Find(_) => {
                    ("f F t T", vec![("Jump to a character", "char"), ("Repeat last find", "; ,")])
                }
                PendingPrefix::Replace => ("r", vec![("Replace the character", "char")]),
            }
        } else {
            let op = self.vim.pending_op?;
            let title = match op {
                Operator::Delete => "Delete · d",
                Operator::Change => "Change · c",
                Operator::Yank => "Yank · y",
                Operator::Indent => "Indent · >",
                Operator::Outdent => "Outdent · <",
            };
            (
                title,
                vec![
                    ("Whole line", op_line(op)),
                    ("Text object", "i / a"),
                    ("Word", "w e b"),
                    ("Line start / end", "0 ^ $"),
                    ("Document start / end", "gg G"),
                    ("Flash target", "s"),
                ],
            )
        };
        let g = geo();
        Some(
            design::Popover::new("vim-which-key")
                .menu()
                .w(px(design::menu_w::MD))
                .child(design::MenuLabel::new(title))
                .children(items.into_iter().map(|(what, keys)| {
                    div()
                        .flex_none()
                        .h(px(g.menu_row_h))
                        .mx(px(g.menu_pad))
                        .px(px(g.menu_row_px))
                        .flex()
                        .items_center()
                        .gap(px(g.menu_gap))
                        .child(
                            div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(what),
                        )
                        .child(design::Kbd::new(keys))
                }))
                .into_any_element(),
        )
    }
}

fn op_line(op: Operator) -> &'static str {
    match op {
        Operator::Delete => "dd",
        Operator::Change => "cc",
        Operator::Yank => "yy",
        Operator::Indent => ">>",
        Operator::Outdent => "<<",
    }
}

/// Full-width punctuation an input method may still send outside Insert, as the key it sits on.
fn normalize_vim_char(c: char) -> char {
    match c {
        '：' => ':',
        '；' => ';',
        '，' => ',',
        '。' => '.',
        '？' => '?',
        '！' => '!',
        '“' | '”' => '"',
        '‘' | '’' => '\'',
        '【' => '[',
        '】' => ']',
        '（' => '(',
        '）' => ')',
        '《' => '<',
        '》' => '>',
        '、' => '/',
        '·' => '`',
        '￥' => '$',
        '…' => '^',
        _ => c,
    }
}

fn to_vim_key(ks: &Keystroke) -> Option<VimKey> {
    let key = ks.key.clone();
    let (ctrl, shift, alt) = (ks.modifiers.control, ks.modifiers.shift, ks.modifiers.alt);
    let ch = if ctrl {
        key.chars().next().filter(|_| key.chars().count() == 1)
    } else if let Some(kc) = &ks.key_char {
        let mut chars = kc.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if !c.is_control() => Some(normalize_vim_char(c)),
            _ => None,
        }
    } else if key == "space" {
        Some(' ')
    } else if key.chars().count() == 1 {
        key.chars().next().map(|c| if shift { c.to_ascii_uppercase() } else { c })
    } else {
        None
    };
    Some(VimKey { key, ch, ctrl, shift, alt })
}

#[cfg(test)]
mod tests {
    use super::{
        Keystroke, Modifiers, Operator, PendingPrefix, WHICH_KEY_DELAY, WHICH_KEY_DELAY_SPACE, px, sticky_goal,
        to_vim_key, which_key_delay,
    };

    fn ks(key: &str, key_char: Option<&str>, m: Modifiers) -> Keystroke {
        Keystroke { modifiers: m, key: key.into(), key_char: key_char.map(str::to_string) }
    }

    #[test]
    fn full_width_punctuation_maps_to_vim_keys() {
        for (fw, ascii) in [
            ("：", ':'),
            ("；", ';'),
            ("，", ','),
            ("。", '.'),
            ("？", '?'),
            ("“", '"'),
            ("【", '['),
            ("】", ']'),
            ("（", '('),
            ("《", '<'),
            ("、", '/'),
            ("￥", '$'),
            ("…", '^'),
        ] {
            assert_eq!(to_vim_key(&ks(fw, Some(fw), Modifiers::default())).unwrap().ch, Some(ascii), "{fw}");
        }
    }

    #[test]
    fn keys_without_text_still_carry_their_letter() {
        assert_eq!(to_vim_key(&ks("a", None, Modifiers { shift: true, ..Default::default() })).unwrap().ch, Some('A'));
        assert_eq!(to_vim_key(&ks("space", None, Modifiers::default())).unwrap().ch, Some(' '));
        let ctrl_r = to_vim_key(&ks("r", Some("\u{12}"), Modifiers { control: true, ..Default::default() })).unwrap();
        assert!(ctrl_r.ctrl && ctrl_r.ch == Some('r'));
        assert_eq!(to_vim_key(&ks("escape", None, Modifiers::default())).unwrap().ch, None);
    }

    /// `l`, `w`, `0`… set the column that the next `j` or `k` keeps.
    #[test]
    fn sideways_moves_drop_the_kept_column() {
        let kept = Some(px(370.));
        assert_eq!(sticky_goal(kept, false, true, false), None);
        assert_eq!(sticky_goal(kept, true, true, false), kept);
        assert_eq!(sticky_goal(kept, false, false, false), kept);
        assert_eq!(sticky_goal(None, false, false, true), Some(px(1.0e6)));
        assert_eq!(sticky_goal(kept, false, true, true), Some(px(1.0e6)));
    }

    /// The card waits for a pause (the space leader's shorter); a count alone shows none.
    #[test]
    fn which_key_waits_for_a_pause() {
        assert_eq!(which_key_delay(false, None, Some(Operator::Delete)), Some(WHICH_KEY_DELAY));
        assert_eq!(which_key_delay(false, Some(PendingPrefix::G), None), Some(WHICH_KEY_DELAY));
        assert_eq!(which_key_delay(true, None, None), Some(WHICH_KEY_DELAY));
        assert_eq!(which_key_delay(false, Some(PendingPrefix::Space), None), Some(WHICH_KEY_DELAY_SPACE));
        assert_eq!(which_key_delay(false, None, None), None);
        assert!(WHICH_KEY_DELAY_SPACE < WHICH_KEY_DELAY);
    }
}
