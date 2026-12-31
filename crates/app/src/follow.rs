//! Bringing what happens on tokio into an entity.

use gpui_kit::{Context, Task};
use tokio::sync::watch;

/// Hands `apply` the value there is, and every newer one, until the sender or the entity is
/// gone or the task is dropped.
pub fn follow<T: 'static, V: Clone + 'static>(
    mut values: watch::Receiver<V>,
    mut apply: impl FnMut(&mut T, V, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Task<()> {
    values.mark_changed();
    cx.spawn(async move |this, cx| {
        while values.changed().await.is_ok() {
            let value = values.borrow_and_update().clone();
            if this.update(cx, |this, cx| apply(this, value, cx)).is_err() {
                return;
            }
        }
    })
}
