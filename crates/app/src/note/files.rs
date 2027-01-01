//! The files attached to the note, in a shelf below its text.

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, Context, Entity, ExternalPaths, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};
use simbi_core::{FileName, NoteFolder};

use super::column;
use crate::jobs::{AttachedFile, FileState, Files};
use crate::ui::Banner;
use crate::windows::{ShownText, ShownThread, show_text, show_thread};

pub struct FileShelf {
    note: NoteFolder,
    files: Entity<Files>,
    _changes: Subscription,
}

impl FileShelf {
    pub fn new(note: NoteFolder, files: Entity<Files>, cx: &mut Context<Self>) -> Self {
        let changes = cx.observe(&files, |_, _, cx| cx.notify());
        Self { note, files, _changes: changes }
    }

    /// The note is at another path now, where other jobs take care of its files.
    pub fn moved(&mut self, note: NoteFolder, files: Entity<Files>, cx: &mut Context<Self>) {
        *self = Self::new(note, files, cx);
        cx.notify();
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
            extensions: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                // The note may be closed by now.
                _ = this.update(cx, |this, cx| this.attach(paths, cx));
            }
        })
        .detach();
    }

    fn drop_files(&mut self, dropped: &ExternalPaths, _: &mut Window, cx: &mut Context<Self>) {
        self.attach(dropped.paths().to_vec(), cx);
    }

    /// Copies the files at `paths` into the note.
    pub fn attach(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.files.update(cx, |files, cx| files.add(paths, cx));
    }

    fn menu(note: &NoteFolder, files: &Entity<Files>, file: &AttachedFile, menu: PopupMenu, cx: &App) -> PopupMenu {
        let path = files.read(cx).file(&file.name);
        let item = |label: &'static str, action: fn(&mut Files, &FileName, &mut Context<Files>)| {
            let (files, name) = (files.clone(), file.name.clone());
            PopupMenuItem::new(label).on_click(move |_, _, cx| files.update(cx, |files, cx| action(files, &name, cx)))
        };
        let revealed = path.clone();
        let converted = (file.state == FileState::Done).then(|| ShownText {
            path: note.context_file(file.name.as_str()),
            title: format!("{} as Markdown", file.name).into(),
            hint: Some("Codex reads this in place of the file. You can correct it.".into()),
        });
        let thread = file.thread.clone().map(|id| ShownThread {
            id,
            title: format!("Converting {}", file.name).into(),
            note: note.clone(),
            is_one_off: true,
        });
        menu.item(PopupMenuItem::new("Open").on_click(move |_, _, cx| cx.open_with_system(&path)))
            .item(PopupMenuItem::new("Reveal in Finder").on_click(move |_, _, cx| cx.reveal_path(&revealed)))
            .separator()
            .when_some(converted, |menu, text| {
                menu.item(PopupMenuItem::new("Open as Markdown").on_click(move |_, _, cx| show_text(text.clone(), cx)))
            })
            .when_some(thread, |menu, thread| {
                let label = "Show the Codex thread";
                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| show_thread(thread.clone(), cx)))
            })
            .when(file.state == FileState::Failed, |menu| menu.item(item("Convert again", Files::retry)))
            .item(item("Move to Trash", Files::remove))
    }

    fn render_file(&self, index: usize, file: AttachedFile, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let name: SharedString = file.name.as_str().to_owned().into();
        let path = self.files.read(cx).file(&file.name);
        let status = match file.state {
            FileState::Waiting => {
                Icon::new(IconName::Clock).xsmall().text_color(theme.muted_foreground).into_any_element()
            }
            FileState::Converting => Spinner::new().xsmall().into_any_element(),
            FileState::Failed => {
                Icon::new(IconName::TriangleAlert).xsmall().text_color(theme.warning).into_any_element()
            }
            FileState::Done => {
                Icon::new(icon_for(&name)).xsmall().text_color(theme.muted_foreground).into_any_element()
            }
        };
        let explanation: SharedString = match file.state {
            FileState::Waiting => format!("{name}\nCodex can use it once ChatGPT is connected.").into(),
            FileState::Converting => format!("{name}\nCodex is reading it.").into(),
            FileState::Failed => format!("{name}\nCodex couldn't read it.").into(),
            FileState::Done => name.clone(),
        };
        let hover = theme.secondary_hover;
        h_flex()
            .id(("file", index))
            .flex_shrink_0()
            .max_w_48()
            .h_7()
            .px_2()
            .gap_1p5()
            .rounded(theme.radius)
            .bg(theme.secondary)
            .hover(|chip| chip.bg(hover))
            .text_xs()
            .child(status)
            .child(div().truncate().child(name))
            .tooltip(move |window, cx| Tooltip::new(explanation.clone()).build(window, cx))
            .on_click(move |event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    cx.open_with_system(&path);
                }
            })
            .context_menu({
                let (note, files) = (self.note.clone(), self.files.clone());
                move |menu, _, cx| Self::menu(&note, &files, &file, menu, cx)
            })
    }
}

impl Render for FileShelf {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let files: Vec<_> = self.files.read(cx).list().collect();
        let error = self.files.read(cx).copy_error().map(|error| {
            let files = self.files.clone();
            Banner::new(format!("The files couldn't be added. {error}"))
                .on_dismiss(move |cx| files.update(cx, Files::dismiss_copy_error))
        });
        let is_copying = self.files.read(cx).is_copying();
        let chips: Vec<_> = files
            .into_iter()
            .enumerate()
            .map(|(index, file)| self.render_file(index, file, cx).into_any_element())
            .collect();
        let target = cx.theme().drop_target;
        let attach = Button::new("attach")
            .ghost()
            .small()
            .icon(Icon::new(IconName::Paperclip))
            .label("Attach files…")
            .loading(is_copying)
            .on_click(cx.listener(|this, _, _, cx| this.pick(cx)));
        v_flex()
            .id("files")
            .w_full()
            .flex_shrink_0()
            .py_2()
            .gap_2()
            .drag_over::<ExternalPaths>(move |shelf, _, _, _| shelf.bg(target))
            .on_drop(cx.listener(Self::drop_files))
            .children(error.map(|error| column().child(error)))
            .child(column().child(h_flex().flex_wrap().gap_1p5().children(chips).child(attach)))
    }
}

fn icon_for(name: &str) -> IconName {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_lowercase());
    match extension.as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "heic" | "webp" | "svg") => IconName::Image,
        Some("mp3" | "m4a" | "wav" | "aac" | "flac" | "ogg") => IconName::AudioLines,
        Some("mp4" | "mov" | "mkv" | "webm") => IconName::Film,
        Some("csv" | "xls" | "xlsx" | "numbers") => IconName::Sheet,
        Some("ppt" | "pptx" | "key") => IconName::Presentation,
        _ => IconName::FileText,
    }
}
