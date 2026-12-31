use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaType, AVMediaTypeAudio};
use tokio::sync::mpsc;

use crate::capture::{Devices, MacDevices};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Denied,
    /// The user hasn't been asked yet.
    Undecided,
}

/// Whether Simbi may use the microphone. Never asks.
pub fn microphone_permission() -> Permission {
    // SAFETY: audio is one of the media types this accepts; others would raise.
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio()) } {
        AVAuthorizationStatus::Authorized => Permission::Granted,
        AVAuthorizationStatus::NotDetermined => Permission::Undecided,
        _ => Permission::Denied,
    }
}

/// Asks for the microphone if the user hasn't decided yet, and returns whether Simbi
/// may use it.
pub async fn request_microphone() -> bool {
    let (sender, mut answer) = mpsc::unbounded_channel();
    ask_for_microphone(sender);
    answer.recv().await.unwrap_or(false)
}

/// Not async, so that no Objective-C object lives across an await.
fn ask_for_microphone(answer: mpsc::UnboundedSender<bool>) {
    let block = RcBlock::new(move |granted: Bool| {
        // Fails when nobody waits any more.
        _ = answer.send(granted.as_bool());
    });
    // SAFETY: audio is one of the media types this accepts, and the block may run on
    // any thread.
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio(), &block) };
}

/// Opens the system's audio for a moment and returns whether that worked. macOS can
/// neither be asked about this permission nor asked for it: trying is what makes it
/// show its prompt the first time. Nothing is read or played. Blocks.
pub fn try_system_audio() -> bool {
    MacDevices.open_system_audio().is_ok()
}

fn audio() -> &'static AVMediaType {
    // SAFETY: a constant of the framework.
    unsafe { AVMediaTypeAudio }.expect("AVFoundation has this constant since macOS 10.7")
}
