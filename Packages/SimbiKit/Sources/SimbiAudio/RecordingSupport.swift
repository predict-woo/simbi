import Foundation
import SimbiKit

/// Support types for `RecordingPipeline` (split out for file size only).

/// Sidecar metadata persisted next to each pending segment upload
/// (`.simbi/pending/{cueIndex}.json`).
public struct PendingSegment: Codable, Equatable, Sendable {
    public var cueIndex: Int
    public var startSec: TimeInterval
    public var endSec: TimeInterval
    public var speaker: Int
    public var continuation: Bool

    static func audioURL(cue: Int, in directory: URL) -> URL {
        directory.appending(path: "\(cue).webm")
    }

    static func sidecarURL(cue: Int, in directory: URL) -> URL {
        directory.appending(path: "\(cue).json")
    }

    /// The segments with a readable sidecar in `directory`, in cue order.
    static func all(in directory: URL) -> [PendingSegment] {
        let files =
            (try? FileManager.default.contentsOfDirectory(
                at: directory, includingPropertiesForKeys: nil)) ?? []
        return files.filter { $0.pathExtension == "json" }
            .compactMap { url in
                do {
                    return try JSONDecoder().decode(
                        PendingSegment.self, from: Data(contentsOf: url))
                } catch {
                    Log.recording.warning(
                        "skipping segment \(url.lastPathComponent), unreadable: \(error)")
                    return nil
                }
            }
            .sorted { $0.cueIndex < $1.cueIndex }
    }

    static func removeFiles(cue: Int, in directory: URL) {
        for url in [audioURL(cue: cue, in: directory), sidecarURL(cue: cue, in: directory)]
        where FileManager.default.fileExists(atPath: url.path) {
            do {
                try FileManager.default.removeItem(at: url)
            } catch {
                Log.recording.warning("removing segment \(url.lastPathComponent) failed: \(error)")
            }
        }
    }

    /// Drops every waiting segment numbered `firstCue` or later.
    static func removeAll(from firstCue: Int, noteFolder: URL) {
        let pending = NoteLayout.pendingDirURL(noteFolder: noteFolder)
        for segment in all(in: pending) where segment.cueIndex >= firstCue {
            removeFiles(cue: segment.cueIndex, in: pending)
        }
    }
}

/// Live-UI snapshot emitted by the pipeline while recording.
public struct RecordingLiveUpdate: Equatable, Sendable {
    /// Note-timeline seconds (base + this session's samples).
    public let elapsed: TimeInterval
    /// Tentative "Speaker N speaking…" indicator slot, nil when silent.
    public let tentativeSpeaker: Int?
}

public enum RecordingPipelineError: Error, Equatable {
    case alreadyRecording
    case notRecording
}
