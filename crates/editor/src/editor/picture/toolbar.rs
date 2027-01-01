//! The toolbar over a picture, and its caption.

use crate::design::toolbar::{TOOLBAR_H, toolbar_layout};
use crate::design::{Button, ButtonGroupSeparator, ButtonSize, TipExt, ToastTone, Toggle, Toolbar};
use crate::editor::overlays::{Probe, at};
use crate::editor::picture::draw::cut_middle;
use crate::editor::picture::size::{nearest_dir, valid_crop};
use crate::editor::picture::viewer::{FULL, caption_scroll};
use crate::editor::picture::{MIN, clampf};
use crate::editor::view::Editor;
use crate::model::{Align, BlockId, BlockKind};
use gpui::*;

impl Editor {
    /// Crop · Reset | Add a caption | left · center · right | Copy above the selected image.
    pub(crate) fn image_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focused = self.focus.is_focused(window);
        let id = match &self.img.crop {
            Some(c) => c.id,
            None => self.active_image(focused)?,
        };
        if self.img.caption_focus == Some(id)
            || self.menu.is_some()
            || self.slash.is_some()
            || self.img.resize.is_some()
            || self.img.lightbox.is_some()
            || self.dragging
            || self.block_drag.is_some()
            || self.crop_dragging()
        {
            return None;
        }
        let rect = self.probed(Probe::Image(id))?;
        let viewport = self.list.viewport_bounds();
        if !rect.intersects(&viewport) {
            return None;
        }
        let b = self.core.block(id)?;
        let BlockKind::Image { src, caption, crop, .. } = &b.kind else { return None };
        let ok = self.img.local(src).is_some();
        let cropping = self.img.crop.as_ref().is_some_and(|c| c.id == id);
        let reset = match &self.img.crop {
            Some(c) if cropping => c.rect != FULL,
            _ => valid_crop(*crop).is_some(),
        };
        let small = !cropping && self.image_geo(id).is_some_and(|(g, _)| g.w.round() < MIN || g.h.round() < MIN);
        let has_caption = caption.as_ref().is_some_and(|c| !c.is_empty());
        let align = b.align;

        // A toolbar (design::toolbar): ghost icon-sm actions, toggles for
        // crop and the alignment.
        let btn = |id: &'static str, ic: &'static str| Button::ghost(id).sized(ButtonSize::Sm).icon(ic);
        let sep = ButtonGroupSeparator::new;
        let act = |f: fn(&mut Editor, BlockId, &mut Window, &mut Context<Editor>)| {
            cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                f(e, id, window, cx);
            })
        };
        let mut bar = Toolbar::new("image-toolbar").on_mouse_down(MouseButton::Left, |_, window, cx| {
            cx.stop_propagation();
            window.prevent_default();
        });
        let mut widths = vec![];
        if ok {
            let crop_btn = if small {
                Toggle::tool("itb-crop")
                    .icon("crop")
                    .disabled(true)
                    .tip_above("Image too small. Enlarge it and try again.", None)
            } else {
                Toggle::tool("itb-crop")
                    .icon("crop")
                    .pressed(cropping)
                    .tip_above(if cropping { "Save crop" } else { "Crop" }, None)
                    .on_mouse_down(
                        MouseButton::Left,
                        act(|e, id, window, cx| {
                            if e.img.crop.as_ref().is_some_and(|c| c.id == id) {
                                e.save_crop(true, window, cx);
                            } else {
                                e.start_crop(id, window, cx);
                            }
                        }),
                    )
            };
            bar = bar.child(crop_btn);
            widths.push(crate::design::toolbar::w::TOGGLE);
            if reset {
                bar = bar.child(
                    btn("itb-reset", "image-reset")
                        .tip_above("Reset image", None)
                        .on_mouse_down(MouseButton::Left, act(|e, id, _, cx| e.reset_crop(id, cx))),
                );
                widths.push(crate::design::toolbar::w::BUTTON);
            }
            bar = bar.child(sep());
            widths.push(crate::design::toolbar::w::SEPARATOR);
        }
        let caption_button = btn("itb-caption", "caption")
            .tip_above(if has_caption { "Edit caption" } else { "Add caption" }, None)
            .on_mouse_down(MouseButton::Left, act(|e, id, window, cx| e.edit_caption(id, window, cx)));
        bar = bar.child(caption_button);
        widths.push(crate::design::toolbar::w::BUTTON);
        // In a row of pictures each fills its column: neither its side nor its share of it has a say.
        let row = self.core.in_picture_row(id);
        if !row {
            bar = bar.child(sep());
            widths.push(crate::design::toolbar::w::SEPARATOR);
        }
        let sides = [
            ("itb-left", "align-left", "Align left", Align::Left),
            ("itb-center", "align-center", "Align center", Align::Center),
            ("itb-right", "align-right", "Align right", Align::Right),
        ];
        // A narrow pane has no room for all three beside the sizes: one button shows the side it is on,
        // each press the next; the sizes leave out 25%, and Show in Finder goes.
        let tight = !row && !cropping && f32::from(viewport.size.width) < 480.;
        if tight {
            let at = sides.iter().position(|s| s.3 == align).unwrap_or(1);
            let (_, ic, tip, _) = sides[at];
            let next = sides[(at + 1) % 3].3;
            bar = bar.child(Toggle::tool("itb-side").icon(ic).tip_above(tip, None).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    e.core.set_align(&[id], next);
                    e.changed_preserving_viewport(window, cx);
                }),
            ));
            widths.push(crate::design::toolbar::w::TOGGLE);
        }
        for (key, ic, tip, a) in sides.into_iter().filter(|_| !row && !tight) {
            let on = align == a;
            bar = bar.child(Toggle::tool(key).icon(ic).pressed(on).tip_above(tip, None).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    e.core.set_align(&[id], a);
                    e.changed_preserving_viewport(window, cx);
                }),
            ));
            widths.push(crate::design::toolbar::w::TOGGLE);
        }
        if !cropping && ok && !row {
            // 25 / 50 / 75 / 100% of the room the picture has (the page, or its column), one undo step each.
            let now = self.image_geo(id).map(|(g, c)| g.w / c.max(1.));
            let g = crate::design::geo();
            let mut style = window.text_style();
            style.font_family = crate::theme::UI_FONT.into();
            bar = bar.child(sep());
            widths.push(crate::design::toolbar::w::SEPARATOR);
            for (key, pct) in [("itb-w25", 25u8), ("itb-w50", 50), ("itb-w75", 75), ("itb-w100", 100)]
                .into_iter()
                .filter(|p| !tight || p.1 != 25)
            {
                let text = format!("{pct}%");
                let lw = f32::from(
                    window
                        .text_system()
                        .shape_line(text.clone().into(), px(g.text), &[style.to_run(text.len())], None)
                        .width,
                );
                let on = now.is_some_and(|f| (f * 100. - pct as f32).abs() < 0.5);
                bar = bar.child(
                    Toggle::tool(key)
                        .label(text)
                        .pressed(on)
                        .tip_above(
                            match pct {
                                25 => "25% of the page",
                                50 => "50% of the page",
                                75 => "75% of the page",
                                _ => "100% of the page",
                            },
                            None,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |e, _, window, cx| {
                                cx.stop_propagation();
                                window.prevent_default();
                                e.set_image_fraction(id, pct as f32 / 100., window, cx);
                            }),
                        ),
                );
                widths.push((lw + 20.).max(32.));
            }
        }
        if !cropping {
            bar = bar.child(sep()).child(btn("itb-copy", "copy").tip_above("Copy", None).on_mouse_down(
                MouseButton::Left,
                act(|e, id, _, cx| {
                    if e.copy_single_block(id, cx) {
                        e.toast_kind(ToastTone::Success, "Image copied", cx);
                    }
                }),
            ));
            widths.extend([crate::design::toolbar::w::SEPARATOR, crate::design::toolbar::w::BUTTON]);
        }
        // where the file is — Copy the picture's path (the whole path in its tip, a press copies it) and
        // Show in Finder, two icons (the path written out would be the widest thing on the bar, for an action seldom used); for a missing image, where it was looked for and the nearest
        // folder that is there. A web picture: Copy link only.
        let copy_btn = |id: &'static str, text: String, tip: String, done: &'static str| {
            btn(id, "link").tip_label(tip, crate::design::TipSide::Above).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    e.toast_kind(ToastTone::Success, done, cx);
                }),
            )
        };
        // (a tip at most 480 wide and inside the window: a long path or address loses its middle)
        let fit = |full: &str| {
            let mut style = window.text_style();
            style.font_family = crate::theme::UI_FONT.into();
            let line_w = |t: &str| {
                f32::from(
                    window
                        .text_system()
                        .shape_line(t.to_string().into(), px(12.), &[style.to_run(t.len())], None)
                        .width,
                )
            };
            let room = (480_f32).min(f32::from(viewport.size.width) - 32.) - 2. * crate::design::geo().tip_px;
            let (mut shown, mut keep) = (full.to_string(), full.chars().count());
            let mut lw = line_w(&shown);
            while lw > room && keep > 8 {
                keep = (keep as f32 * room / lw).floor().min(keep as f32 - 1.) as usize;
                shown = cut_middle(full, keep);
                lw = line_w(&shown);
            }
            shown
        };
        if (src.starts_with("http://") || src.starts_with("https://")) && !cropping {
            bar = bar.child(sep()).child(copy_btn(
                "itb-link",
                src.to_string(),
                format!("{}\n{}", fit(src), "Copy Link"),
                "Link copied",
            ));
            widths.extend([crate::design::toolbar::w::SEPARATOR, crate::design::toolbar::w::BUTTON]);
        } else if let Some((path, there)) = self.img.on_disk(src).filter(|_| !cropping) {
            let target = if there { Some(path.clone()) } else { nearest_dir(&path) };
            let target = target.filter(|_| !tight);
            let abs = path.to_string_lossy().into_owned();
            bar = bar.child(sep()).child(copy_btn(
                "itb-path",
                abs.clone(),
                format!("{}\n{}", fit(&abs), "Copy Image Path"),
                "Copied",
            ));
            widths.extend([crate::design::toolbar::w::SEPARATOR, crate::design::toolbar::w::BUTTON]);
            if let Some(target) = target {
                bar = bar.child(
                    Button::ghost("itb-reveal")
                        .sized(ButtonSize::Sm)
                        .icon("folder")
                        .tip_above("Show in Finder", None)
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            // a folder opens as itself; a file is shown selected in its folder
                            if target.is_dir() { cx.open_with_system(&target) } else { cx.reveal_path(&target) }
                        }),
                );
                widths.push(crate::design::toolbar::w::BUTTON);
            }
        }
        let (_, w) = toolbar_layout(&widths);
        let x = clampf(
            f32::from(rect.center().x) - w / 2.,
            f32::from(viewport.left()) + 8.,
            f32::from(viewport.right()) - w - 8.,
        );
        // Above the picture, else below it; a picture taller than the view keeps it in sight at the
        // view's top (and clear of the keyboard's bar), as the system's own menus stay on screen.
        let above = f32::from(rect.top()) - 8. - TOOLBAR_H;
        let bottom = f32::from(viewport.bottom()) - 8. - TOOLBAR_H;
        let y = if above >= f32::from(viewport.top()) { above } else { f32::from(rect.bottom()) + 8. };
        let y = if y > bottom { (f32::from(viewport.top()) + 8.).min(bottom) } else { y };
        Some(at(self.rel(point(px(x), px(y))), Anchor::TopLeft, bar))
    }

    /// Add a caption / Edit caption: shows the description and puts the caret in it.
    pub(crate) fn edit_caption(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        if self.img.crop.is_some() {
            self.save_crop(false, window, cx);
        }
        // An empty description is only shown while it's being typed (it's
        // dropped again on blur), so this isn't an undo step.
        if let Some(BlockKind::Image { caption, .. }) = self.core.block_mut(id).map(|b| &mut b.kind)
            && caption.is_none()
        {
            *caption = Some(String::new());
        }
        if let Some(rect) = self.probed(Probe::Image(id)) {
            let viewport = self.list.viewport_bounds();
            let bottom = viewport.bottom();
            let dy = caption_scroll(rect.bottom().into(), viewport.top().into(), bottom.into());
            if dy > 0. {
                self.list.scroll_by(px(dy));
            }
        }
        self.img.caption_focus = Some(id);
        if let Some(f) = self.caption_field(id) {
            window.focus(&f.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// The description field lost focus: an empty one goes away.
    pub(crate) fn caption_blurred(&mut self, id: BlockId, cx: &mut Context<Self>) {
        if self.img.caption_focus == Some(id) {
            self.img.caption_focus = None;
        }
        if let Some(BlockKind::Image { caption, .. }) = self.core.block_mut(id).map(|b| &mut b.kind)
            && caption.as_deref() == Some("")
        {
            *caption = None;
        }
        cx.notify();
    }
}
