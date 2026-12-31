import Foundation

/// Runs `body` with defaults of its own. They live in a temporary folder: a
/// suite with a plain name leaves a file in ~/Library/Preferences for good.
func withTemporaryDefaults(_ body: (UserDefaults) throws -> Void) throws {
    let folder = FileManager.default.temporaryDirectory
        .appending(path: "simbi-defaults-\(UUID().uuidString)", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    guard let defaults = UserDefaults(suiteName: folder.appending(path: "defaults").path) else {
        throw CocoaError(.fileNoSuchFile)
    }
    try body(defaults)
}
