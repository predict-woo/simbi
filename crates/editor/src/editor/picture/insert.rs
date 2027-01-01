//! Pictures brought in: picked, dropped or pasted files, copied beside the page.

use crate::editor::core::{DropPlace, EditKind, Pos, Selection, TITLE};
use crate::editor::picture::local_file;
use crate::editor::view::Editor;
use crate::model::{Align, Block, BlockId, BlockKind, RichText};
use crate::pictures::store::{
    BAD_DIMS, BAD_FORMAT, MAX_BYTES, TOO_BIG, is_local_image_file, is_svg_ext, store_image_in, takes,
};
use crate::pictures::svg::svg_size;
use crate::theme::Theme;
use gpui::*;
use std::path::{Path, PathBuf};

impl Editor {
    /// Several at once, inserted in the order picked.
    pub(crate) fn pick_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Insert image".into()),
            extensions: Some(crate::editor::picture::PICKABLE.iter().map(|e| SharedString::from(*e)).collect()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update_in(cx, |e, window, cx| e.insert_image_files(&paths, window, cx));
            }
        })
        .detach();
    }

    /// Picked pictures: one alone after the caret's block; several one after the other, as one undo step.
    fn insert_image_files(&mut self, paths: &[std::path::PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if paths.len() < 2 {
            for p in paths {
                self.insert_image_file(p, window, cx)
            }
            return;
        }
        let mut blocks = vec![];
        let dir = self.files_dir();
        for p in paths {
            match crate::editor::picture::insert::image_block_from_file_in(&dir, p) {
                Ok(b) => blocks.push(b),
                Err(msg) => self.toast(msg, cx),
            }
        }
        if blocks.is_empty() {
            return;
        }
        blocks.push(Block::text(""));
        self.core.paste_blocks(blocks);
        self.changed(window, cx);
    }

    /// A picked picture: its copy in the assets keeps its name, as a dropped one's does.
    fn insert_image_file(&mut self, p: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let b = match crate::editor::picture::insert::image_block_from_file_in(&self.files_dir(), p) {
            Ok(b) => b,
            Err(msg) => return self.toast(msg, cx),
        };

        let nid = self.core.insert_block(b);
        let p = self.core.ensure_paragraph_after(nid);
        self.core.sel = Selection::caret(Pos::new(p, 0));
        self.changed(window, cx);
    }

    /// Dragged files over the page: the drop line follows the pointer.
    pub(crate) fn file_drag_move(&mut self, ev: &DragMoveEvent<ExternalPaths>, _: &mut Window, cx: &mut Context<Self>) {
        let p = ev.event.position;
        self.file_drag_over(p, ev.bounds.contains(&p), cx);
    }

    /// `file_drag_move` at `p`, `inside` the page.
    pub(crate) fn file_drag_over(&mut self, p: Point<Pixels>, inside: bool, cx: &mut Context<Self>) {
        let d = inside.then(|| self.file_drop_at(p)).flatten();
        if d != self.img.file_drop {
            self.img.file_drop = d;
            cx.notify();
        }
    }

    pub(crate) fn file_drop_line(&self) -> Option<AnyElement> {
        let (_, _, l) = self.img.file_drop?;
        let o = self.content_origin.get();
        // The drop indicator: a 2pt accent line, its ends rounded.
        Some(
            div()
                .absolute()
                .left(l.left() - o.x)
                .top(l.top() - o.y)
                .w(l.size.width)
                .h(px(2.))
                .rounded(px(1.))
                .bg(Theme::primary())
                .into_any_element(),
        )
    }

    pub(crate) fn drop_files(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_file_paths(paths.paths(), window, cx)
    }

    /// `drop_files` of these paths, where the last `file_drag_over` put the drop.
    pub(crate) fn drop_file_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let drop = self.img.file_drop.take();
        let target = drop.map(|(t, p, _)| (t, p)).or_else(|| self.caret_drop());
        self.insert_files(paths, target, window, cx);
    }

    /// Where files go without a drop line: after the caret's block (before the first, from the title).
    pub(crate) fn caret_drop(&self) -> Option<(BlockId, DropPlace)> {
        let h = self.core.sel.head.block;
        match self.core.doc.blocks.first() {
            Some(first) if h == TITLE => Some((first.id, DropPlace::Before)),
            _ if self.core.block(h).is_some() => Some((h, DropPlace::After)),
            _ => self.core.doc.blocks.last().map(|b| (b.id, DropPlace::After)),
        }
    }

    /// Pictures dropped or pasted, at `target`.
    pub(crate) fn insert_files(
        &mut self,
        paths: &[PathBuf],
        target: Option<(BlockId, DropPlace)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = self.files_dir();
        let pics = paths.iter().filter(|p| {
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
            takes(&ext)
        });
        let mut blocks = vec![];
        let mut err = None;
        for p in pics {
            match image_block_from_file_in(&dir, p) {
                Ok(b) => blocks.push(b),
                Err(e) => err = Some(e),
            }
        }
        if let Some(e) = err {
            self.toast(e, cx);
        }
        let Some(last) = blocks.last().map(|b| b.id) else { return cx.notify() };
        match target {
            Some((t, place)) => self.core.insert_blocks_at(blocks, t, place),
            None => {
                self.core.checkpoint(EditKind::Other);
                self.core.doc.blocks.extend(blocks);
            }
        }
        self.core.clear_block_sel();
        self.core.cell_sel = None;
        self.core.sel = Selection::caret(Pos::new(last, 0));
        window.focus(&self.focus, cx);
        self.changed(window, cx);
    }
}

/// A new image block for pasted or picked bytes, stored in the assets
/// folder (format, size and pixel checks on upload).
pub(crate) fn image_block_from(assets: &Path, bytes: &[u8], ext: &str) -> Result<Block, &'static str> {
    image_block_named(assets, bytes, ext, None)
}

/// `image_block_from` for a file that has a name of its own, which its copy keeps.
/// The picture copied into `assets`, as an image block.
pub(super) fn image_block_named(
    assets: &Path,
    bytes: &[u8],
    ext: &str,
    name: Option<&str>,
) -> Result<Block, &'static str> {
    let path = store_image_in(assets, bytes, ext, name)?;
    // An SVG's PNG is drawn at twice its size or more: shown at the SVG's own width.
    let width = if is_svg_ext(&ext.to_ascii_lowercase()) { svg_size(bytes).map(|(w, _)| w.round()) } else { None };
    let mut b = Block::new(
        BlockKind::Image {
            src_kind: "src".into(),
            src: path.to_string_lossy().to_string(),
            width,
            height: None,
            caption: None,
            crop: None,
            share: None,
        },
        RichText::default(),
    );
    b.align = Align::Center;
    Ok(b)
}

/// A picked or dropped picture file, copied into `assets` (`Editor::files_dir`), as an image block.
pub(crate) fn image_block_from_file_in(assets: &Path, p: &Path) -> Result<Block, &'static str> {
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !p.is_file() || !takes(&ext) {
        return Err(BAD_FORMAT);
    }
    if std::fs::metadata(p).map(|m| m.len()).unwrap_or(0) > MAX_BYTES {
        return Err(TOO_BIG);
    }
    let bytes = std::fs::read(p).map_err(|_| BAD_DIMS)?;
    let b = image_block_named(assets, &bytes, &ext, p.file_stem().and_then(|s| s.to_str()))?;
    // The copy in the assets keeps the picture's change time, as a copy in the Finder does.
    if let (BlockKind::Image { src, .. }, Some((_, changed))) = (&b.kind, fdl_core::vfs::file_times(p)) {
        let _ = fdl_core::vfs::set_modified(Path::new(src), changed);
    }
    Ok(b)
}

/// One line of pasted text that is nothing but a local image file path
/// (`file://` counts): the file to take in, if it is really an image
/// that exists. WeChat puts such a line in the pasteboard instead of
/// image data.
pub(crate) fn local_image_path(line: &str) -> Option<PathBuf> {
    let p = local_file(line.trim())?;
    is_local_image_file(&p).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::{image_block_from_file_in, image_block_named, local_image_path};

    use crate::editor::picture::remote::{localize_images_in, looks_svg};

    use crate::editor::picture::is_svg_text;
    use crate::model::{Block, BlockKind, RichText};

    use crate::pictures::store::is_local_image_file;

    /// an SVG file, a `data:` SVG written out or in base64, and SVG code become a PNG drawn
    /// sharp from it, shown at the SVG's own width; an empty one is refused.
    #[test]
    fn svg_pictures_come_in_as_sharp_pngs() {
        use base64::Engine;
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60" viewBox="0 0 120 60"><rect width="120" height="60" fill="#3b82f6"/><circle cx="30" cy="30" r="20" fill="#fff"/></svg>"##;
        let dir = fdl_core::vfs::TestDir::new("quiet-svg");
        let assets = dir.join(".assets");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("logo.svg");
        std::fs::write(&file, svg).unwrap();
        assert!(is_local_image_file(&file));
        let check = |b: &Block| {
            let BlockKind::Image { src, width, .. } = &b.kind else { panic!("not a picture") };
            assert!(src.ends_with(".png"), "{src}");
            assert_eq!(*width, Some(120.));
            let (w, h) = image::image_dimensions(src).unwrap();
            assert_eq!((w, h), (512, 256), "twice its size, at least 512 on the long side");
            let px = image::open(src).unwrap().to_rgba8();
            assert_eq!(px.get_pixel(2, 2).0, [0x3b, 0x82, 0xf6, 255]);
            assert_eq!(px.get_pixel(128, 128).0, [255, 255, 255, 255]);
        };
        check(&image_block_from_file_in(&assets, &file).unwrap());
        let percent = svg.replace('<', "%3C").replace('>', "%3E").replace('#', "%23").replace('"', "'");
        let b64 = base64::engine::general_purpose::STANDARD.encode(svg);
        for src in [
            format!("data:image/svg+xml,{percent}"),
            format!("data:image/svg+xml;utf8,{svg}").replace('#', "%23"),
            format!("data:image/svg+xml;base64,{b64}"),
        ] {
            let mut blocks = vec![Block::new(
                BlockKind::Image {
                    src_kind: "src".into(),
                    src,
                    width: None,
                    height: None,
                    caption: None,
                    crop: None,
                    share: None,
                },
                RichText::default(),
            )];
            localize_images_in(&assets, &mut blocks);
            assert_eq!(blocks.len(), 1);
            check(&blocks[0]);
        }
        assert!(is_svg_text(&format!("<?xml version=\"1.0\"?>\n{svg}\n")));
        assert!(!is_svg_text("<svg> is how a picture starts"));
        check(&image_block_named(&assets, svg.as_bytes(), "svg", None).unwrap());
        assert!(looks_svg(format!("<?xml version=\"1.0\"?><!-- x -->{svg}").as_bytes()) && !looks_svg(b"\x89PNG"));
        assert!(
            image_block_named(
                &assets,
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#,
                "svg",
                None
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_image_path_takes_only_existing_image_files() {
        let dir = fdl_core::vfs::TestDir::new("fdl-imgpath");
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("shot.png");
        std::fs::write(&png, b"not decoded, only named").unwrap();
        let shown = png.display().to_string();
        assert_eq!(local_image_path(&shown).as_deref(), Some(png.as_path()));
        assert_eq!(local_image_path(&format!("  file://{shown}  ")).as_deref(), Some(png.as_path()));
        // Not there, wrong type, or relative: text, not an image.
        assert_eq!(local_image_path(&dir.join("gone.png").display().to_string()), None);
        assert_eq!(local_image_path(&dir.join("notes.txt").display().to_string()), None);
        assert_eq!(local_image_path("shot.png"), None);
        assert_eq!(local_image_path("https://example.com/a.png"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
