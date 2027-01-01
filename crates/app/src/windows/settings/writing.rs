//! How the text editors behave.

use gpui_kit::assets::IconName;
use gpui_kit::component::setting::{SettingGroup, SettingItem, SettingPage};

use super::switch;

pub fn page() -> SettingPage {
    let checks = [
        SettingItem::new("Check spelling", switch(|settings| &mut settings.spell_check_enabled))
            .description("Underlines words that may be misspelled. Right-click one for suggestions."),
        SettingItem::new("Check grammar", switch(|settings| &mut settings.writing.grammar_check))
            .description("Underlines sentences that may be wrong."),
    ];
    let typing = [
        SettingItem::new("Markdown shortcuts", switch(|settings| &mut settings.writing.markdown_shortcuts)).description(
            "Typing #, -, > or ``` and a space makes a heading, list, quote or code block. **bold** and `code` take \
             their style.",
        ),
        SettingItem::new("Pair brackets and quotes", switch(|settings| &mut settings.writing.auto_pair))
            .description("An opening one adds its closing one. With text selected, they go around it."),
        SettingItem::new("Smart punctuation", switch(|settings| &mut settings.writing.smart_punctuation))
            .description("Straight quotes become curly, two hyphens a dash, and three dots an ellipsis."),
        SettingItem::new("Work out sums", switch(|settings| &mut settings.writing.calculate))
            .description("Typing = after a sum adds its answer, as in 3.14*2.5+144^0.5="),
        SettingItem::new("Paste web addresses as links", switch(|settings| &mut settings.writing.paste_url_as_link))
            .description("Pasted over selected words, an address makes them a link instead of replacing them."),
    ];
    let focus = [
        SettingItem::new("Typewriter mode", switch(|settings| &mut settings.writing.typewriter))
            .description("Keeps the line you write in the middle of the page."),
        SettingItem::new("Paragraph focus", switch(|settings| &mut settings.writing.paragraph_focus))
            .description("Fades everything but the paragraph you are in."),
        SettingItem::new("Smooth caret", switch(|settings| &mut settings.writing.smooth_caret))
            .description("The caret glides to its next place."),
    ];
    let more = [
        SettingItem::new("Vim mode", switch(|settings| &mut settings.writing.vim))
            .description("Normal, Insert and Visual modes in the text. Esc returns to Normal."),
        SettingItem::new("Pictures from the web", switch(|settings| &mut settings.writing.remote_pictures))
            .description("Shows pictures that a note links to. Their websites can tell when you look at them."),
    ];
    SettingPage::new("Writing")
        .icon(IconName::PenLine)
        .group(SettingGroup::new().title("Corrections").items(checks))
        .group(SettingGroup::new().title("Typing").items(typing))
        .group(SettingGroup::new().title("Focus").items(focus))
        .group(SettingGroup::new().title("More").items(more))
}
