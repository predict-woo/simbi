//! A picture in the page.

use crate::design::{Pointer, icon};
use crate::editor::block::{Env, R};
use crate::editor::picture::crop::CropEdit;
use crate::editor::picture::size::{crop_display, geometry};
use crate::editor::picture::viewer::{FULL, RADIUS};
use crate::editor::picture::{Retry, Src, local_file};
use crate::editor::view::Editor;
use crate::model::{Align, Block, BlockKind};
use crate::pictures::picture;
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

/// `s` with its middle cut to "…" so `keep` characters remain, half from
/// either end (the folder it starts in and the file name both stay).
pub(super) fn cut_middle(s: &str, keep: usize) -> String {
    let n = s.chars().count();
    if n <= keep {
        return s.to_string();
    }
    let tail = keep / 2;
    let head = keep - tail;
    let mut out: String = s.chars().take(head).collect();
    out.push('…');
    out.extend(s.chars().skip(n - tail));
    out
}

pub(crate) fn spinning(id: &'static str, size: f32, color: Hsla, period: f32) -> AnyElement {
    svg()
        .path("quiet/icons/spinner.svg")
        .size(px(size))
        .flex_none()
        .text_color(color)
        .with_animation(id, Animation::new(Duration::from_secs_f32(period)).repeat(), |s, t| {
            s.with_transformation(Transformation::rotate(percentage(t)))
        })
        .into_any_element()
}

/// `.loading`: the 50px grey spinner in the image's box.
pub(super) fn loading_el() -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(spinning("img-loading", 50., crate::theme::c(0xc9cacb), 2.))
        .into_any_element()
}

/// The error box: its content depends on the box size. A quiet fill in a
/// hairline, crisp corners, 13pt secondary text and a link-coloured Click to retry.
/// `missing`: the file a missing image was looked for at, shown under The file is missing
/// when there is room.
pub(super) fn error_el(
    w: f32,
    h: f32,
    missing: Option<&Path>,
    blocked: bool,
    border: Hsla,
    retry: Option<Retry>,
) -> AnyElement {
    let text = |s: &'static str| div().text_size(px(13.)).line_height(px(24.)).my(px(4.)).child(s);
    let link = |s: &'static str| {
        let r = retry.clone();
        div().id("img-retry").text_color(Theme::link()).cursor_control().child(s).on_mouse_down(
            MouseButton::Left,
            move |_, _, cx| {
                cx.stop_propagation();
                if let Some(r) = &r {
                    r(cx);
                }
            },
        )
    };
    // 12pt UI text runs about 7pt a character; the box keeps 15 either side
    let path = missing.filter(|_| w > 120. && h > 96.).map(|p| {
        div()
            .text_size(px(12.))
            .line_height(px(16.))
            .whitespace_nowrap()
            .child(cut_middle(&p.to_string_lossy(), ((w - 30.) / 7.) as usize))
    });
    let body = if missing.is_some() {
        (w > 58. && h > 58.).then(|| text("File not found").into_any_element())
    } else if blocked && w > 220. && h > 58. {
        Some(text("").flex().child("Web image not downloaded. ").child(link("Load")).into_any_element())
    } else if w > 162. && h > 58. {
        Some(text("").flex().child("Could not load. ").child(link("Retry")).into_any_element())
    } else if w > 58. && h > 58. {
        Some(text("").child(link("Retry")).into_any_element())
    } else {
        None
    };
    div()
        .absolute()
        .inset_0()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(border)
        .bg(Theme::card())
        .px(px(15.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .text_color(Theme::quiet())
        .font_family(crate::theme::UI_FONT)
        .when(w > 120. && h > 162., |d| d.child(icon("image-broken", 56., Theme::quiet()).mb(px(8.))))
        .children(body)
        .children(path)
        .into_any_element()
}

impl R<'_> {
    pub(crate) fn image(&self, b: &Block, env: Env, cx: &mut Context<Editor>) -> AnyElement {
        let BlockKind::Image { src, width, height, caption, crop, share, .. } = &b.kind else {
            return div().into_any_element();
        };
        let ed = self.ed;
        let ui = &ed.img;
        let id = b.id;
        let container = if env.width > 0. { env.width } else { ed.content_width() };
        if !self.ghost {
            ui.containers.borrow_mut().insert(id, container);
        }
        let source = ui.resolve(src);
        let natural = match &source {
            Src::Local(p) => ui.dims(p),
            _ => None,
        };
        let g = geometry(*width, *height, *crop, *share, env.row, natural, container);
        let cropping = !self.ghost && ui.crop.as_ref().is_some_and(|c| c.id == id);
        let (bw, bh) = if cropping { crop_display(&g, container) } else { (g.w, g.h) };
        let active = !self.ghost && ed.image_active(id, self.focused);
        let hovered = !self.ghost && ui.hover == Some(id);
        let show_caption = caption.as_ref().is_some_and(|c| !c.is_empty() || (active && !ed.read_only));
        let ok = matches!(source, Src::Local(_));
        // The accent marks only the selection; the pointer gets a
        // quiet darker hairline.
        let ring = if active {
            Theme::primary()
        } else if hovered {
            crate::theme::ca(0, 0.16)
        } else {
            Theme::line()
        };
        // Whole images round their corners; a crop (or the crop tool) shows square ones.
        let radius = if cropping || g.crop != FULL { 0. } else { RADIUS };

        let weak = cx.weak_entity();
        let src_s = src.clone();
        let retry: Rc<dyn Fn(&mut App)> = Rc::new(move |cx: &mut App| {
            let _ = weak.update(cx, |e, cx| e.retry_image(&src_s, cx));
        });
        let content = match source {
            Src::Local(p) => {
                let (iw, ih, ix, iy) = if g.crop != FULL && !cropping {
                    (g.fw, g.fh, -g.crop[0] * g.fw, -g.crop[1] * g.fh)
                } else {
                    (bw, bh, 0., 0.)
                };
                let r = retry.clone();
                div()
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .child(
                        picture(&p, iw.max(ih))
                            .absolute()
                            .left(px(ix))
                            .top(px(iy))
                            .w(px(iw))
                            .h(px(ih))
                            .rounded(px(radius))
                            .object_fit(ObjectFit::Fill)
                            .with_loading(loading_el)
                            .with_fallback(move || error_el(bw, bh, None, false, ring, Some(r.clone())))
                            .id(("img", id.0)),
                    )
                    .into_any_element()
            }
            Src::Pending => loading_el(),
            Src::Missing => error_el(bw, bh, local_file(src).as_deref(), false, ring, None),
            Src::Failed => error_el(bw, bh, None, false, ring, Some(retry)),
            Src::Blocked => error_el(bw, bh, None, true, ring, Some(retry)),
        };
        // `.img:after`: drawn inside the image — a 2pt accent ring when
        // selected, the quiet hairline under the pointer.
        let outline = (ok && !cropping && (active || hovered)).then(|| {
            let d = div().absolute().inset_0().rounded(px(radius));
            if active { d.border_2().border_color(Theme::primary()) } else { d.border_1().border_color(ring) }
        });
        // Resize handles: white dots with a soft drop, the accent rim once selected. None in a row
        // of pictures: each fills its column, the columns' gaps size them.
        let handles = (ok && !self.ghost && !cropping && !ed.read_only && !env.row && (active || hovered)).then(|| {
            [(true, true), (false, true), (true, false), (false, false)].map(|(left, top)| {
                let cursor =
                    if left == top { CursorStyle::ResizeUpLeftDownRight } else { CursorStyle::ResizeUpRightDownLeft };
                div()
                    .id(("img-handle", id.0 * 4 + left as u64 * 2 + top as u64))
                    .absolute()
                    .size(px(20.))
                    .map(|d| if left { d.left(px(-9.)) } else { d.right(px(-9.)) })
                    .map(|d| if top { d.top(px(-9.)) } else { d.bottom(px(-9.)) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(cursor)
                    .child(
                        div()
                            .size(px(10.))
                            .rounded_full()
                            .bg(gpui::white())
                            .border_1()
                            .border_color(if active { Theme::primary() } else { crate::theme::rgbaf(0, 0, 0, 0.24) })
                            .shadow(vec![BoxShadow {
                                color: crate::theme::rgbaf(0, 0, 0, 0.1),
                                offset: point(px(0.), px(1.)),
                                blur_radius: px(2.),
                                spread_radius: px(0.),
                                inset: false,
                            }]),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            e.start_resize(id, left, cursor, ev.position.x, window, cx);
                        }),
                    )
            })
        });
        let overlay = cropping.then(|| ui.crop.as_ref().map(|c| self.crop_overlay(c, bw, bh, cx))).flatten();
        let boxes = ui.boxes.clone();
        let recorder = (!self.ghost).then(|| {
            canvas(
                move |bounds, _, _| {
                    boxes.borrow_mut().insert(id, bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
        });
        let image_box = div()
            .id(("image-box", id.0))
            .relative()
            .flex_none()
            .w(px(bw))
            .h(px(bh))
            .cursor(CursorStyle::Arrow)
            .child(content)
            .children(outline)
            .when_some(handles, |d, hs| d.children(hs))
            .children(overlay)
            .children(recorder)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                    // A click on the selected image opens the viewer (on release, so that a press can
                    // drag it), and so does the second click of a double click (the first selected it;
                    // as in Feishu).
                    e.img.press_open = None;
                    let can_open = e.img.lightbox.is_none() && !ev.modifiers.shift && e.img.crop.is_none();
                    let active = e.image_active(id, e.focus.is_focused(window));
                    let draggable = !ev.modifiers.platform && !e.read_only;
                    if can_open && (ev.click_count == 2 && (active)) {
                        cx.stop_propagation();
                        window.prevent_default();
                        e.open_lightbox(id, window, cx);
                    } else if can_open && ev.click_count == 1 && active {
                        cx.stop_propagation();
                        window.prevent_default();
                        e.img.press_open = Some(id);
                        if draggable {
                            e.press_handle(id, ev.position);
                        }
                        cx.notify();
                    } else if ev.click_count == 1 && !ev.modifiers.shift && e.img.crop.is_none() && draggable {
                        // Pressed on the picture itself, it can be dragged as its handle is: beside
                        // another picture for a row, or anywhere in the page. The click still selects it.
                        e.press_handle(id, ev.position);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |e, _: &MouseUpEvent, window, cx| {
                    // Released without dragging it: the viewer.
                    let dragged = e.block_drag.as_ref().is_some_and(|d| d.started);
                    if e.img.press_open.take() == Some(id) && !dragged && e.img.lightbox.is_none() {
                        e.open_lightbox(id, window, cx);
                    }
                }),
            );
        // `.caption-editor-area`: 6px below, as wide as the image; the block
        // keeps 4px below it (`.with-caption`). The caption: 13pt, light,
        // the caption grey, centred.
        let caption_el = show_caption.then(|| {
            let wrap = div().id(("image-caption", id.0)).mt(px(6.)).w_full().flex().font_family(crate::theme::UI_FONT);
            if self.ghost {
                return wrap
                    .justify_center()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::LIGHT)
                    .text_color(Theme::quiet())
                    .child(caption.clone().unwrap_or_default())
                    .into_any_element();
            }
            wrap.child(ed.caption_view(id, crate::editor::caption::CaptionKind::Image, bw, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|e, _, _, cx| {
                        // Keep the image selected while its caption field is
                        // clicked: an empty caption is only drawn while the
                        // image is active, so clearing it would remove the
                        // field before the click can focus it.
                        cx.stop_propagation();
                        e.menu = None;
                        cx.notify();
                    }),
                )
                .into_any_element()
        });
        div()
            .w_full()
            .flex()
            .map(|d| match b.align {
                Align::Left | Align::Justify => d.justify_start(),
                Align::Center => d.justify_center(),
                Align::Right => d.justify_end(),
            })
            .when(show_caption, |d| d.pb(px(4.)))
            .child(div().flex().flex_col().w(px(bw)).child(image_box).children(caption_el))
            .into_any_element()
    }
}

impl Editor {
    /// The layer over the page while a handle or the crop box is dragged:
    /// keeps the cursor and the events with the drag.
    pub(crate) fn image_drag_layer(&self) -> Option<AnyElement> {
        let cursor = match (&self.img.resize, &self.img.crop) {
            (Some(r), _) => r.cursor,
            (_, Some(CropEdit { drag: Some(d), .. })) => d.cursor,
            _ => return None,
        };
        Some(div().id("image-drag-layer").absolute().inset_0().occlude().cursor(cursor).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::cut_middle;

    use crate::editor::picture::size::nearest_dir;

    /// A missing picture's long path keeps its two ends; Show in Finder finds the nearest folder there.
    #[test]
    fn image_path_cut_in_the_middle() {
        assert_eq!(cut_middle("abcdef", 6), "abcdef");
        assert_eq!(cut_middle("media/0123456789.png", 9), "media….png");
        assert_eq!(cut_middle("日本語のファイル名", 4), "日本…ル名");
        let dir = fdl_core::vfs::TestDir::new("img-nearest");
        std::fs::create_dir_all(dir.join("media")).unwrap();
        assert_eq!(nearest_dir(&dir.join("media").join("gone").join("x.png")), Some(dir.join("media")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
