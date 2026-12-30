import AppKit

/// The "choose your notes folder" open panel shared by Settings and the
/// onboarding folder step. Returns the standardized pick, nil on cancel.
@MainActor
enum NotesFolderPicker {
    static func choose(startingAt directory: URL) -> URL? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Use Folder"
        panel.message = "Choose the folder Simbi keeps its notes in."
        panel.directoryURL = directory
        let validator = Validator()
        panel.delegate = validator
        // The panel holds its delegate weakly.
        let response = withExtendedLifetime(validator) { panel.runModal() }
        guard response == .OK, let url = panel.url else { return nil }
        return url.standardizedFileURL
    }

    /// The panel shows the error itself and stays open for another choice.
    private final class Validator: NSObject, NSOpenSavePanelDelegate {
        func panel(_ sender: Any, validate url: URL) throws {
            guard FileManager.default.isWritableFile(atPath: url.path) else {
                throw UnwritableFolder(name: url.lastPathComponent)
            }
        }
    }

    private struct UnwritableFolder: LocalizedError {
        let name: String
        var errorDescription: String? { "Simbi can't save notes in \u{201C}\(name)\u{201D}." }
        var recoverySuggestion: String? {
            "You don't have permission to change this folder. Choose another one."
        }
    }
}
