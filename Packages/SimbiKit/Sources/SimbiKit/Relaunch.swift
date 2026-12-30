import Foundation

/// Quit-and-restart support for changes that only take effect on launch
/// (the home-root latch in `SimbiHome.activeRootURL`).
public enum Relaunch {
    /// Spawns a detached `open` of the app bundle that waits for this process
    /// to be gone, however long quitting takes: until then `open` would only
    /// bring the quitting instance to the front. The path travels as an
    /// argument to sidestep quoting. Returns false (logged) when the helper can't
    /// start — the caller must then stay open rather than quit into
    /// nothing.
    public static func spawnRelauncher(bundlePath: String) -> Bool {
        let helper = Process()
        helper.executableURL = URL(filePath: "/bin/sh")
        helper.arguments = [
            "-c", #"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; exec /usr/bin/open "$0""#,
            bundlePath, String(ProcessInfo.processInfo.processIdentifier),
        ]
        do {
            try helper.run()
            return true
        } catch {
            Log.app.error("relaunch helper failed to start: \(error)")
            return false
        }
    }
}
