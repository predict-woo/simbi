//! Whether macOS lets Simbi hear anything.

use std::time::Duration;

use gpui_kit::{AppContext as _, Context, Task};
use simbi_audio::{Permission, microphone_permission, request_microphone, try_system_audio};

/// How often to look whether the user has changed something in System Settings.
const POLL: Duration = Duration::from_secs(1);

pub struct Permissions {
    pub microphone: Permission,
    /// macOS only tells by letting Simbi try, and asks the user the first time. So this is
    /// undecided until the user wants it tried.
    pub system_audio: Permission,
    /// For looking at the design: nobody is asked, and everything is granted.
    is_made_up: bool,
    asking: Option<Task<()>>,
    _poll: Option<Task<()>>,
}

impl Permissions {
    pub fn new(is_made_up: bool, cx: &mut Context<Self>) -> Self {
        let poll = (!is_made_up).then(|| {
            cx.spawn(async move |this, cx| {
                while this.update(cx, Self::look).is_ok() {
                    cx.background_executor().timer(POLL).await;
                }
            })
        });
        let undecided = Permission::Undecided;
        Self { microphone: undecided, system_audio: undecided, is_made_up, asking: None, _poll: poll }
    }

    pub fn ask_for_microphone(&mut self, cx: &mut Context<Self>) {
        if self.is_made_up {
            self.set_microphone(Permission::Granted, cx);
            return;
        }
        self.asking = Some(cx.spawn(async move |this, cx| {
            request_microphone().await;
            _ = this.update(cx, |this, cx| {
                this.asking = None;
                this.look(cx);
            });
        }));
    }

    pub fn ask_for_system_audio(&mut self, cx: &mut Context<Self>) {
        if self.is_made_up {
            self.set_system_audio(Permission::Granted, cx);
        } else {
            self.try_system_audio(cx);
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        self.set_microphone(microphone_permission(), cx);
        // Once it was denied, trying again asks nobody and notices when that changes.
        if self.system_audio == Permission::Denied && self.asking.is_none() {
            self.try_system_audio(cx);
        }
    }

    fn try_system_audio(&mut self, cx: &mut Context<Self>) {
        let trying = cx.background_spawn(async { try_system_audio() });
        self.asking = Some(cx.spawn(async move |this, cx| {
            let permission = if trying.await { Permission::Granted } else { Permission::Denied };
            _ = this.update(cx, |this, cx| {
                this.asking = None;
                this.set_system_audio(permission, cx);
            });
        }));
    }

    fn set_microphone(&mut self, permission: Permission, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.microphone, permission) != permission {
            cx.notify();
        }
    }

    fn set_system_audio(&mut self, permission: Permission, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.system_audio, permission) != permission {
            cx.notify();
        }
    }
}
