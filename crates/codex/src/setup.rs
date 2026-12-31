use std::time::Duration;

use simbi_core::CodexPreview;
use tokio::sync::watch;
use tokio::time::interval;

use crate::Installation;

/// How often [`SetupState::watch`] looks. It is two small file reads.
const PERIOD: Duration = Duration::from_secs(2);

/// How far the user got with setting up ChatGPT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupState {
    /// ChatGPT.app is missing, whatever sign-in may be left on disk.
    NotInstalled,
    /// Nobody is signed in, or only with an API key.
    SignedOut,
    Connected,
}

impl SetupState {
    pub fn of(installation: &Installation) -> Self {
        if installation.binary().is_none() {
            Self::NotInstalled
        } else if installation.credentials().is_none() {
            Self::SignedOut
        } else {
            Self::Connected
        }
    }

    /// The state from now on. It changes within seconds of the user installing ChatGPT
    /// or signing in. With a `preview` it always is that.
    pub fn watch(installation: Installation, preview: Option<CodexPreview>) -> watch::Receiver<Self> {
        let current = move || preview.map_or_else(|| Self::of(&installation), Self::from);
        let (state, receiver) = watch::channel(current());
        tokio::spawn(async move {
            let mut ticks = interval(PERIOD);
            loop {
                tokio::select! {
                    () = state.closed() => return,
                    _ = ticks.tick() => {}
                }
                let current = current();
                state.send_if_modified(|state| std::mem::replace(state, current) != current);
            }
        });
        receiver
    }
}

impl From<CodexPreview> for SetupState {
    fn from(preview: CodexPreview) -> Self {
        match preview {
            CodexPreview::NotInstalled => Self::NotInstalled,
            CodexPreview::SignedOut => Self::SignedOut,
            CodexPreview::Connected => Self::Connected,
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::time::Instant;

    use super::*;
    use crate::testing::TemporaryInstallation;

    #[test]
    fn the_app_comes_first_and_the_sign_in_second() {
        let installation = TemporaryInstallation::empty();
        assert_eq!(SetupState::of(&installation), SetupState::NotInstalled);
        installation.sign_in("token", "account");
        assert_eq!(SetupState::of(&installation), SetupState::NotInstalled, "a sign-in without the app is no use");

        let installation = TemporaryInstallation::empty();
        installation.install("");
        assert_eq!(SetupState::of(&installation), SetupState::SignedOut);
        installation.sign_in("token", "account");
        assert_eq!(SetupState::of(&installation), SetupState::Connected);
    }

    #[tokio::test(start_paused = true)]
    async fn signing_in_shows_within_seconds() {
        let installation = TemporaryInstallation::empty();
        installation.install("");
        let mut state = SetupState::watch(installation.clone(), None);
        assert_eq!(*state.borrow_and_update(), SetupState::SignedOut);

        installation.sign_in("token", "account");
        let start = Instant::now();
        state.changed().await.unwrap();
        assert_eq!(*state.borrow(), SetupState::Connected);
        assert!(start.elapsed() <= PERIOD);
    }

    #[tokio::test(start_paused = true)]
    async fn a_preview_hides_the_real_state() {
        let mut state = SetupState::watch(TemporaryInstallation::empty().clone(), Some(CodexPreview::Connected));
        assert_eq!(*state.borrow_and_update(), SetupState::Connected);
        assert!(tokio::time::timeout(PERIOD * 5, state.changed()).await.is_err());
    }
}
