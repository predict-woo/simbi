//! Telling the user what is in the way of a document, and asking what to do about it.

use gpui_kit::component::button::Button;
use gpui_kit::{App, Context, Entity};

use super::{Document, Trouble};
use crate::ui::Banner;

pub fn trouble_banner(document: &Entity<Document>, cx: &App) -> Option<Banner> {
    let button = |id: &'static str, label: &'static str, action: fn(&mut Document, &mut Context<Document>)| {
        let document = document.clone();
        Button::new(id).label(label).outline().on_click(move |_, _, cx| document.update(cx, action))
    };
    Some(match document.read(cx).trouble()? {
        Trouble::Conflict => Banner::new("This file changed outside Simbi while you were editing it.")
            .action(button("take-file", "Use that version", Document::take_file))
            .action(button("keep-edits", "Keep mine", Document::keep_edits)),
        Trouble::SaveFailed => Banner::new("Your latest changes aren't saved. Check that the disk has free space.")
            .action(button("save", "Try again", Document::save)),
        Trouble::Unreadable => Banner::new("This file can't be read as text, so Simbi leaves it alone."),
    })
}
