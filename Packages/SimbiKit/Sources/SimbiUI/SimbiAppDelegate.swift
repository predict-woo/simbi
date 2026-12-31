import AppKit

/// Holds a quit back until live recordings are closed.
public final class SimbiAppDelegate: NSObject, NSApplicationDelegate {
    public func applicationShouldTerminate(
        _ sender: NSApplication
    ) -> NSApplication.TerminateReply {
        guard RecordingActivity.shared.isRecording else { return .terminateNow }
        Task {
            await RecordingController.finishAll()
            sender.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }
}
