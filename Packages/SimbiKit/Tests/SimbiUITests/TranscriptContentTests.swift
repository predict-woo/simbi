import Foundation
import SimbiKit
import Testing

@testable import SimbiUI

@Suite("TranscriptContent")
struct TranscriptContentTests {
    private func cue(_ index: Int, _ start: Double, _ speaker: String) -> VTTEntry {
        .cue(
            index: index, start: start, end: start + 5, speaker: speaker, text: "t",
            continuation: false)
    }

    private var content: TranscriptContent {
        TranscriptContent(
            VTTDocument(
                entries: [
                    .sessionStart(n: 1, wallClock: .now, offset: 0),
                    cue(1, 0, "Zoe"),
                    .gap(start: 5, end: 20),
                    cue(2, 20, "Adam"),
                    .sessionEnd(n: 1, wallClock: .now, offset: 25),
                    .sessionStart(n: 2, wallClock: .now, offset: 25),
                    cue(3, 25, "Zoe"),
                ]))
    }

    @Test("session ends have no row, and rows keep their entry's place")
    func rows() {
        #expect(content.rows.map(\.id) == [0, 1, 2, 3, 5, 6])
    }

    @Test("a speaker has one color throughout")
    func speakerSlots() {
        let slots = [1, 3, 6].map { id in content.rows.first { $0.id == id }?.speakerSlot }
        #expect(slots == [1, 0, 1])
    }

    @Test("playback and citations find the row past a session end")
    func lookups() {
        #expect(content.row(at: 26) == 6)
        #expect(content.row(at: 10) == nil)
        #expect(content.row(citedAt: 10) == 1)
        #expect(content.row(citedAt: 27) == 6)
    }
}
