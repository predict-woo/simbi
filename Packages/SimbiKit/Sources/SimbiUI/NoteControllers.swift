import Foundation

/// Everything Simbi runs for a note, across its per-note controllers. They
/// all hold the note's path, so a folder may only be renamed, moved or
/// trashed after asking here.
@MainActor
enum NoteControllers {
    /// Why `folder` (a note, or a folder with notes in it) has to stay where
    /// it is for now; nil when it can move.
    static func busyReason(in folder: URL) -> String? {
        if RecordingController.registry.all(in: folder).contains(where: \.status.isCapturing) {
            return "It is being recorded. Stop the recording first."
        }
        if ImportController.registry.all(in: folder).contains(where: \.isImporting) {
            return "An audio file is being imported into it. Wait for the import to finish."
        }
        if SummaryController.registry.all(in: folder).contains(where: { $0.status == .working }) {
            return "Its AI notes are being written. Try again in a moment."
        }
        if FilesModel.registry.all(in: folder).contains(where: \.isAddingFiles) {
            return "Files are being added to it. Try again in a moment."
        }
        if FilesModel.registry.all(in: folder).contains(where: \.isConverting) {
            return "Its files are being converted. Try again in a moment."
        }
        return nil
    }

    /// Whether nothing at all is happening in the note any more: also no
    /// cue left to transcribe or to review.
    static func isQuiet(noteFolderURL: URL) -> Bool {
        guard busyReason(in: noteFolderURL) == nil else { return false }
        return RecordingController.registry[noteFolderURL]?.isSettled ?? true
    }

    /// Ends the controllers of `folder` and of every note inside it, right
    /// before it is moved. What they leave unfinished is on disk, and the
    /// note's new controllers pick it up at the new path.
    static func retire(in folder: URL) {
        for controller in RecordingController.registry.removeAll(in: folder) { controller.retire() }
        for controller in TitleController.registry.removeAll(in: folder) { controller.retire() }
        for model in FilesModel.registry.removeAll(in: folder) { model.retire() }
        _ = ImportController.registry.removeAll(in: folder)
        _ = SummaryController.registry.removeAll(in: folder)
    }
}
