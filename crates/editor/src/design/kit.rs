//! GPUI Kit's base: unstyled primitives that these controls put shadcn's look on.

use gpui::*;

pub(crate) fn init(cx: &mut App) {
    super::tooltip::install(cx);
}

/// A window that shows the view `build` makes, as the app's windows do.
#[cfg(test)]
pub(crate) fn test_window<V: Render + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> (Entity<V>, VisualTestContext) {
    cx.update(|cx| {
        if !cx.has_global::<Ready>() {
            gpui_base::init(cx);
            init(cx);
            cx.set_global(Ready);
        }
    });
    let mut view = None;
    let window = cx.add_window(|window, cx| {
        let built = build(window, cx);
        view = Some(built.clone());
        gpui_base::Root::new(built, window, cx)
    });
    (view.expect("built"), VisualTestContext::from_window(window.into(), cx))
}

#[cfg(test)]
struct Ready;
#[cfg(test)]
impl Global for Ready {}
