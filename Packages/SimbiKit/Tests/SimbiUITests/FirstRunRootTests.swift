import Foundation
import SimbiKit
import Testing

@testable import SimbiUI

/// The first-run contract with the notes folder. `SimbiHome.activeRootURL`
/// latches on first access, so nothing the app builds before the wizard
/// finishes may touch it: whatever does pins the process (and the notes)
/// to `~/Simbi`, whatever folder the user went on to pick. Each case runs
/// in its own process, because the latch is once per process.
@Suite("First-run notes folder")
struct FirstRunRootTests {
    /// What the wizard's Finish leaves behind, without writing real
    /// defaults: the argument domain is in-memory and read first.
    private static func chooseRoot(_ url: URL) {
        UserDefaults.standard.setVolatileDomain(
            [SimbiHome.overrideRootDefaultsKey: url.path], forName: UserDefaults.argumentDomain)
    }

    private static let chosen = FileManager.default.temporaryDirectory
        .appending(path: "simbi-first-run-choice", directoryHint: .isDirectory)

    @Test("the main window built before the wizard finishes doesn't pin the default folder")
    func mainWindowLeavesRootOpen() async {
        await #expect(processExitsWith: .success) {
            await MainActor.run { _ = SimbiRootView() }
            Self.chooseRoot(Self.chosen)
            #expect(SimbiHome.activeRootURL.path == Self.chosen.standardizedFileURL.path)
        }
    }

    @Test("the Settings scene built at launch doesn't pin the default folder")
    func settingsLeavesRootOpen() async {
        await #expect(processExitsWith: .success) {
            await MainActor.run { _ = SettingsView() }
            Self.chooseRoot(Self.chosen)
            #expect(SimbiHome.activeRootURL.path == Self.chosen.standardizedFileURL.path)
        }
    }
}
