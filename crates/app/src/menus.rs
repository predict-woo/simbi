//! The menu bar, and the commands that work in every window.

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::{App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, actions};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use simbi_editor::actions as editor;

use crate::app::Simbi;
use crate::library::SIDEBAR;
use crate::transcript::PLAYER;
use crate::updates::Updates;
use crate::windows::{self, IDLE, RECORDING_PANEL};

actions!(
    simbi,
    [
        Quit,
        ShowAbout,
        CheckForUpdates,
        ShowSettings,
        ShowSetup,
        Hide,
        HideOthers,
        ShowAll,
        CloseWindow,
        Minimize,
        Zoom,
        NewNote,
        /// Records into a new note.
        NewRecording,
        NewFolder,
        NewChat,
        ShowChats,
        ToggleSidebar,
        ToggleTranscript,
        /// Plays the recording of the open note, or pauses it.
        PlayPause,
        SkipBack,
        SkipForward,
    ]
);

pub fn init(cx: &mut App) {
    // Where a key has nothing else to do. Text needs them all. Menus and a button that was reached
    // with the Tab key need the space key, and the sidebar folds and unfolds with the arrows.
    let spare_arrows = format!("{IDLE} || {PLAYER}");
    let spare_space = format!("{spare_arrows} || {SIDEBAR} && !PopupMenu");
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-,", ShowSettings, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("escape", CloseWindow, Some(RECORDING_PANEL)),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-n", NewNote, None),
        KeyBinding::new("alt-cmd-r", NewRecording, None),
        KeyBinding::new("shift-cmd-n", NewFolder, None),
        KeyBinding::new("cmd-t", NewChat, None),
        KeyBinding::new("alt-cmd-c", ShowChats, None),
        KeyBinding::new("ctrl-cmd-s", ToggleSidebar, None),
        KeyBinding::new("alt-cmd-t", ToggleTranscript, None),
        KeyBinding::new("space", PlayPause, Some(&spare_space)),
        KeyBinding::new("left", SkipBack, Some(&spare_arrows)),
        KeyBinding::new("right", SkipForward, Some(&spare_arrows)),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &ShowAbout, _| show_about());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &ShowSetup, cx| windows::show_setup(cx));
    cx.set_menus(menus());
}

/// The commands that need a notes folder. The menu bar shows them dimmed until then.
pub fn init_for_notes(cx: &mut App) {
    cx.on_action(|_: &NewNote, cx| _ = windows::show_new_note(cx));
    cx.on_action(|_: &NewRecording, cx| windows::record_new_note(cx));
    cx.on_action(|_: &ShowSettings, cx| windows::show_settings(cx));
    let updates = Simbi::global(cx).updates.clone();
    // Without an updater the menu item stays dimmed.
    if updates.read(cx).is_supported() {
        cx.on_action(move |_: &CheckForUpdates, cx| updates.update(cx, Updates::check));
    }
}

/// The Mac's own panel, with the icon and the version from the app's `Info.plist`.
fn show_about() {
    if let Some(main_thread) = MainThreadMarker::new() {
        NSApplication::sharedApplication(main_thread).orderFrontStandardAboutPanel(None);
    }
}

fn menus() -> Vec<Menu> {
    let separator = MenuItem::separator;
    vec![
        Menu::new("Simbi").items([
            MenuItem::action("About Simbi", ShowAbout),
            MenuItem::action("Check for Updates…", CheckForUpdates),
            separator(),
            MenuItem::action("Settings…", ShowSettings),
            separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            separator(),
            MenuItem::action("Hide Simbi", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            separator(),
            MenuItem::action("Quit Simbi", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Note", NewNote),
            MenuItem::action("New Recording", NewRecording),
            MenuItem::action("New Folder", NewFolder),
            separator(),
            MenuItem::action("Chat About This Note", ShowChats),
            MenuItem::action("New Chat", NewChat),
            separator(),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            separator(),
            MenuItem::action("Copy as Markdown", editor::CopyMarkdown),
            MenuItem::action("Paste as Plain Text", editor::PastePlain),
            separator(),
            MenuItem::action("Find…", editor::Find),
            MenuItem::action("Find and Replace…", editor::FindAndReplace),
            MenuItem::action("Find Next", editor::FindNext),
            MenuItem::action("Find Previous", editor::FindPrevious),
        ]),
        Menu::new("Format").items([
            MenuItem::action("Bold", editor::Bold),
            MenuItem::action("Italic", editor::Italic),
            MenuItem::action("Underline", editor::Underline),
            MenuItem::action("Strikethrough", editor::Strike),
            MenuItem::action("Code", editor::InlineCode),
            MenuItem::action("Link…", editor::Link),
            separator(),
            MenuItem::action("Paragraph", editor::TurnText),
            MenuItem::action("Heading 1", editor::TurnH1),
            MenuItem::action("Heading 2", editor::TurnH2),
            MenuItem::action("Heading 3", editor::TurnH3),
            MenuItem::action("Bullet List", editor::TurnBullet),
            MenuItem::action("Numbered List", editor::TurnOrdered),
            MenuItem::action("Task List", editor::TurnTodo),
            MenuItem::action("Quote", editor::TurnQuote),
            MenuItem::action("Code Block", editor::TurnCode),
            separator(),
            MenuItem::action("Insert Table", editor::InsertTable),
            MenuItem::action("Insert Divider", editor::InsertDivider),
            separator(),
            MenuItem::action("Space Out Chinese and Latin Text", editor::SpaceCjk),
        ]),
        // AppKit adds the item for full screen.
        Menu::new("View").items([
            MenuItem::action("Show or Hide Sidebar", ToggleSidebar),
            MenuItem::action("Show or Hide Transcript", ToggleTranscript),
        ]),
        Menu::new("Window").items([MenuItem::action("Minimize", Minimize), MenuItem::action("Zoom", Zoom)]),
        Menu::new("Help").items([MenuItem::action("Welcome to Simbi", ShowSetup)]),
    ]
}
