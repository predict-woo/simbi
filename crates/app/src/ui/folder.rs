//! Showing and picking folders.

use std::path::{Path, PathBuf};

use gpui_kit::{App, PathPromptOptions, Window};

/// A path as people write it, such as `~/Simbi`.
pub fn abbreviated(path: &Path) -> String {
    match std::env::home_dir().and_then(|user| path.strip_prefix(user).ok().map(Path::to_owned)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Lets the user pick a folder, or create one. Nothing happens when they change their mind.
pub fn pick_folder(window: &mut Window, cx: &mut App, on_pick: impl FnOnce(PathBuf, &mut Window, &mut App) + 'static) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Choose".into()),
        extensions: None,
    });
    window
        .spawn(cx, async move |cx| {
            if let Ok(Ok(Some(folders))) = picked.await
                && let Some(folder) = folders.into_iter().next()
            {
                // The window may be closed by now.
                _ = cx.update(|window, cx| on_pick(folder, window, cx));
            }
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_own_folder_is_a_tilde() {
        let user = std::env::home_dir().unwrap();
        assert_eq!(abbreviated(&user.join("Notes/Work")), "~/Notes/Work");
        assert_eq!(abbreviated(&user), "~");
        assert_eq!(abbreviated(Path::new("/Volumes/Notes")), "/Volumes/Notes");
    }
}
