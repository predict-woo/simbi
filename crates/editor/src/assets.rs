//! The editor's own pictures and the fonts its formulas are set in, built into the program.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::{LazyLock, Mutex, PoisonError};

use gpui::{AssetSource, SharedString};

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

/// Pictures made while drawing (an equation's pieces, a diagram's words), by path.
static GENERATED: LazyLock<Mutex<HashMap<String, Vec<u8>>>> = LazyLock::new(Mutex::default);

/// Keeps `svg` at a path under `prefix` named by its contents, for an `svg()` element to draw.
pub(crate) fn generated(prefix: &str, svg: String) -> SharedString {
    let mut hasher = DefaultHasher::new();
    svg.hash(&mut hasher);
    let path = format!("{prefix}{:016x}.svg", hasher.finish());
    GENERATED.lock().unwrap_or_else(PoisonError::into_inner).entry(path.clone()).or_insert_with(|| svg.into_bytes());
    path.into()
}

/// The fonts formulas are set in.
pub(crate) fn math_fonts() -> impl Iterator<Item = &'static [u8]> {
    FILES.iter().filter(|(path, _)| path.ends_with(".ttf")).map(|(_, bytes)| *bytes)
}

/// Everything under `quiet/`. The app's own asset source asks here for those paths.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some(svg) = GENERATED.lock().unwrap_or_else(PoisonError::into_inner).get(path) {
            return Ok(Some(Cow::Owned(svg.clone())));
        }
        Ok(FILES.iter().find(|(name, _)| *name == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(FILES.iter().filter(|(name, _)| name.starts_with(path)).map(|(name, _)| SharedString::from(*name)).collect())
    }
}
