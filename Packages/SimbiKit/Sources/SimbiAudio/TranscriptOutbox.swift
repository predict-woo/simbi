import Foundation
import SimbiKit

/// The single writer for `transcript.vtt`: an ordered queue of
/// entries created synchronously by the pipeline in note-timeline order.
/// NOTE entries are ready immediately; cues become ready when their
/// transcription reaches a terminal state. The head is appended as soon as
/// it is ready, so the file is always valid WebVTT and cues appear strictly
/// in timestamp order regardless of completion order.
///
/// Not Sendable: owned by and confined to the pipeline actor, so entry
/// creation is synchronous and order is by construction.
public final class TranscriptOutbox {
    private enum Slot {
        case ready(VTTEntry)
        case awaitingText(
            index: Int, start: TimeInterval, end: TimeInterval, speaker: String,
            continuation: Bool)
    }

    private var queue: [Slot] = []
    private let fileURL: URL
    private let noteName: String
    /// Why the entry at the head couldn't be written; nil while writing
    /// works. The entry stays queued for the next `flush()`.
    public private(set) var writeError: (any Error)?

    public init(fileURL: URL, noteName: String) {
        self.fileURL = fileURL
        self.noteName = noteName
    }

    /// Enqueues an immediately-ready NOTE entry (session/gap). Returns the
    /// cues this wrote to the file, like `flush()`.
    @discardableResult
    public func append(_ entry: VTTEntry) -> [Int] {
        queue.append(.ready(entry))
        return flush()
    }

    /// Reserves the ordering slot for a flushed cue.
    public func reserveCue(
        index: Int, start: TimeInterval, end: TimeInterval, speaker: String,
        continuation: Bool
    ) {
        queue.append(
            .awaitingText(
                index: index, start: start, end: end, speaker: speaker,
                continuation: continuation))
    }

    /// Marks a reserved cue terminal (transcription text or `[inaudible]`).
    /// Returns the cues this wrote to the file, like `flush()`.
    @discardableResult
    public func fulfillCue(index: Int, text: String) -> [Int] {
        for (i, slot) in queue.enumerated() {
            if case .awaitingText(index, let start, let end, let speaker, let continuation) = slot {
                queue[i] = .ready(
                    .cue(
                        index: index, start: start, end: end,
                        speaker: Self.sanitizeSpeaker(speaker),
                        text: Self.sanitizeText(text), continuation: continuation))
                break
            }
        }
        return flush()
    }

    /// Writes every entry that is ready, in order, and returns the cues
    /// among them. An entry leaves the queue only once it is in the file.
    @discardableResult
    public func flush() -> [Int] {
        var written: [Int] = []
        writeError = nil
        while case .ready(let entry)? = queue.first {
            do {
                try appendToFile(VTT.render(entry))
            } catch {
                writeError = error
                break
            }
            queue.removeFirst()
            if case .cue(let index, _, _, _, _, _) = entry { written.append(index) }
        }
        return written
    }

    /// True when every queued entry is in the file.
    public var isDrained: Bool { queue.isEmpty }

    /// One edit to an existing cue. Each changed field carries the value it
    /// was based on, and applies only while the file still says that: an
    /// edit made from an older copy never undoes a newer one. Timestamps
    /// and numbering are never editable.
    public struct CueEdit: Equatable, Sendable {
        public struct Change: Equatable, Sendable {
            public let from: String
            public let to: String

            public init(from: String, to: String) {
                self.from = from
                self.to = to
            }

            /// Nil when there is nothing to change.
            init?(ifChangedFrom from: String, to: String) {
                guard from != to else { return nil }
                self.init(from: from, to: to)
            }

            func applied(to current: String) -> String { current == from ? to : current }
        }

        public let index: Int
        public let speaker: Change?
        public let text: Change?

        public init(index: Int, speaker: Change? = nil, text: Change? = nil) {
            self.index = index
            self.speaker = speaker
            self.text = text
        }
    }

    /// Rewrites the payload of each edited cue in place. Runs on the
    /// pipeline actor like every other write, so it is serialized against
    /// appends — the whole point of the fixer merge (the fixer never
    /// touches this file). Everything except the edited payloads —
    /// numbering, timestamps, NOTE blocks, unknown blocks — is preserved
    /// byte-for-byte, and nothing is written unless the result re-parses.
    public func applyEdits(_ edits: [CueEdit]) throws {
        guard !edits.isEmpty, FileManager.default.fileExists(atPath: fileURL.path) else { return }
        let byIndex = Dictionary(edits.map { ($0.index, $0) }) { _, last in last }
        let original = try String(contentsOf: fileURL, encoding: .utf8)
        let lines = original.components(separatedBy: "\n")

        var out: [String] = []
        var i = 0
        while i < lines.count {
            // A cue block: bare integer line, then a timing line.
            guard let cueIndex = Int(lines[i]), i + 1 < lines.count,
                lines[i + 1].contains(" --> "), let edit = byIndex[cueIndex]
            else {
                out.append(lines[i])
                i += 1
                continue
            }
            out.append(contentsOf: lines[i...(i + 1)])
            i += 2
            let payloadEnd = lines[i...].firstIndex(of: "") ?? lines.endIndex
            let payload = lines[i..<payloadEnd].joined(separator: "\n")
            i = payloadEnd
            guard let (speaker, text) = VTT.splitPayload(payload) else {
                out.append(payload)
                continue
            }
            out.append(
                VTT.voicePayload(
                    speaker: Self.sanitizeSpeaker(edit.speaker?.applied(to: speaker) ?? speaker),
                    text: Self.sanitizeText(edit.text?.applied(to: text) ?? text)))
        }
        let updated = out.joined(separator: "\n")
        guard updated != original else { return }
        guard (try? VTTParser.parse(updated)) != nil else {
            Log.recording.error("fixer merge produced unparseable VTT; edits discarded")
            return
        }
        try updated.write(to: fileURL, atomically: true, encoding: .utf8)
    }

    /// Payload text must stay one line and must not contain the cue-timing
    /// arrow (WebVTT forbids it in cue text).
    static func sanitizeText(_ text: String) -> String {
        text.components(separatedBy: .newlines)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
            .replacingOccurrences(of: "-->", with: "→")
            .trimmingCharacters(in: .whitespaces)
    }

    /// A `>` inside the voice tag would end it early.
    static func sanitizeSpeaker(_ speaker: String) -> String {
        speaker.replacingOccurrences(of: ">", with: "")
            .components(separatedBy: .newlines)
            .joined(separator: " ")
            .trimmingCharacters(in: .whitespaces)
    }

    /// The per-cue diff between the fixer's snapshot ("before" — what the
    /// pipeline copied into the worktree at ping time) and the fixer's
    /// edited copy ("after"). Only changed payloads of cues present in BOTH
    /// survive: deletions, additions, renumbering, and timestamp changes
    /// are ignored by construction, and an unparseable copy yields nothing
    /// — the prompt rules the fixer used to be trusted with are enforced
    /// here instead.
    public static func fixerEdits(before: String, after: String) -> [CueEdit] {
        guard before != after,
            let beforeDocument = try? VTTParser.parse(before),
            let afterDocument = try? VTTParser.parse(after)
        else { return [] }
        var beforeCues: [Int: (speaker: String, text: String)] = [:]
        for case .cue(let index, _, _, let speaker, let text, _) in beforeDocument.entries {
            beforeCues[index] = (speaker, text)
        }
        var edits: [CueEdit] = []
        for case .cue(let index, _, _, let speaker, let text, _) in afterDocument.entries {
            guard let old = beforeCues[index], old != (speaker, text) else { continue }
            edits.append(
                CueEdit(
                    index: index, speaker: .init(ifChangedFrom: old.speaker, to: speaker),
                    text: .init(ifChangedFrom: old.text, to: text)))
        }
        return edits
    }

    private func appendToFile(_ block: String) throws {
        if !FileManager.default.fileExists(atPath: fileURL.path) {
            try VTT.header(noteName: noteName).write(to: fileURL, atomically: true, encoding: .utf8)
        }
        let handle = try FileHandle(forWritingTo: fileURL)
        defer { try? handle.close() }
        let end = try handle.seekToEnd()
        do {
            // One write per entry: the file is valid WebVTT after every append.
            try handle.write(contentsOf: Data(block.utf8))
        } catch {
            // Disk full can leave half an entry, and the retry appends it whole.
            try? handle.truncate(atOffset: end)
            throw error
        }
    }
}
