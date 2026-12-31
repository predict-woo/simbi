// M2 spike: the full recording pipeline against the REAL diarization model,
// completely silent — `say -o` synthesizes speech to files (nothing is
// played), and the PCM is fed straight into RecordingPipeline.ingest.
//
// Two sessions:
//   1. voice A speaks, 7 s pause, voice B speaks  → cues + speaker switch + gap
//   2. resume: voice A speaks again               → appended session, numbering continues
//
// PASS criteria: transcript parses, has both sessions' notes, cues
// disjoint/ordered, ≥ 3 s between session-1 cues across the pause, ≥ 2
// distinct speakers in session 1, a cue in session 2, audio.webm duration ==
// total ingested.

import AVFoundation
import CodexKit
import Foundation
import SimbiAudio
import SimbiKit

func fail(_ step: String, _ message: String) -> Never {
    print("FAIL \(step): \(message)")
    exit(1)
}

func run(_ tool: String, _ args: [String]) throws {
    let process = Process()
    process.executableURL = URL(filePath: tool)
    process.arguments = args
    try process.run()
    process.waitUntilExit()
    guard process.terminationStatus == 0 else {
        throw NSError(
            domain: "spike", code: Int(process.terminationStatus),
            userInfo: [NSLocalizedDescriptionKey: "\(tool) exited \(process.terminationStatus)"])
    }
}

/// Synthesizes `text` with `voice` to 16 kHz mono Float32 samples. Writes
/// files only — no audio device is touched.
func synthesize(_ text: String, voice: String, in dir: URL) throws -> [Float] {
    let aiff = dir.appending(path: "\(voice)-\(UUID().uuidString).aiff")
    let wav = dir.appending(path: "\(voice)-\(UUID().uuidString).wav")
    try run("/usr/bin/say", ["-v", voice, "-o", aiff.path, text])
    try run(
        "/usr/bin/afconvert", ["-f", "WAVE", "-d", "LEF32@16000", "-c", "1", aiff.path, wav.path])
    let file = try AVAudioFile(forReading: wav)
    let buffer = AVAudioPCMBuffer(
        pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length))!
    try file.read(into: buffer)
    return Array(
        UnsafeBufferPointer(start: buffer.floatChannelData![0], count: Int(buffer.frameLength)))
}

let workDir = FileManager.default.temporaryDirectory
    .appending(path: "simbi-pipeline-spike-\(UUID().uuidString)")
try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true)
defer { try? FileManager.default.removeItem(at: workDir) }

// --note <path>: write into a real note folder (kept) instead of temp.
let noteFolder: URL
if let flagIndex = CommandLine.arguments.firstIndex(of: "--note"),
    CommandLine.arguments.count > flagIndex + 1
{
    noteFolder = URL(filePath: CommandLine.arguments[flagIndex + 1])
    try FileManager.default.createDirectory(at: noteFolder, withIntermediateDirectories: true)
    let marker = noteFolder.appending(path: "note.md")
    if !FileManager.default.fileExists(atPath: marker.path) {
        try "# M3 transcription demo\n".write(to: marker, atomically: true, encoding: .utf8)
    }
} else {
    noteFolder = workDir.appending(path: "Spike Note")
    try FileManager.default.createDirectory(at: noteFolder, withIntermediateDirectories: true)
}

print("synthesizing speech (files only, silent)…")
let speechA1 = try synthesize(
    "Hello, this is the first speaker. I am talking about the Simbi recording pipeline, "
        + "and I will keep going long enough to make a solid first segment.",
    voice: "Samantha", in: workDir)
let speechB = try synthesize(
    "And this is a completely different second speaker, with a lower voice, "
        + "responding right after the first one finished talking.",
    voice: "Daniel", in: workDir)
let speechA2 = try synthesize(
    "Back again after resuming the recording in a brand new session.",
    voice: "Samantha", in: workDir)

// Session 1 timeline: A, 7 s silence (> 2 s ⇒ NOTE gap with ~1 s upload
// pads at both edges), B, 1 s silence tail.
var session1: [Float] = speechA1
session1.append(contentsOf: [Float](repeating: 0, count: 7 * 16000))
session1.append(contentsOf: speechB)
session1.append(contentsOf: [Float](repeating: 0, count: 16000))

// --real: M3 mode — upload segments to the real transcribe endpoint.
let useRealTranscriber = CommandLine.arguments.contains("--real")
struct SilentTranscriber: Transcriber {
    static let text = "[spike: no upload]"
    func transcribe(webmFile: URL) async throws -> String { Self.text }
}

let transcriber: any Transcriber =
    useRealTranscriber ? CodexTranscriber(appServer: AppServerClient()) : SilentTranscriber()
print("transcriber: \(useRealTranscriber ? "REAL backend-api/transcribe" : "stub")")
let pipeline = RecordingPipeline(
    noteFolderURL: noteFolder, transcriber: transcriber, diarizer: NemotronStream())

print("loading the Nemotron diarizer (downloads and compiles on first run)…")
let prepStart = Date()
try await pipeline.start()
print(String(format: "session 1 started (prepare took %.1f s)", -prepStart.timeIntervalSinceNow))

let inferStart = Date()
for batchStart in stride(from: 0, to: session1.count, by: 1600) {
    let batch = Array(session1[batchStart..<min(batchStart + 1600, session1.count)])
    try await pipeline.ingest(samples: batch)
}
try await pipeline.stop()
let audioSeconds = Double(session1.count) / 16000
print(
    String(
        format: "session 1: %.1f s audio diarized in %.1f s (%.1fx realtime)",
        audioSeconds, -inferStart.timeIntervalSinceNow,
        audioSeconds / -inferStart.timeIntervalSinceNow))

// Session 2: resume, speak, stop.
try await pipeline.start()
var session2: [Float] = speechA2
session2.append(contentsOf: [Float](repeating: 0, count: 8000))
for batchStart in stride(from: 0, to: session2.count, by: 1600) {
    let batch = Array(session2[batchStart..<min(batchStart + 1600, session2.count)])
    try await pipeline.ingest(samples: batch)
}
try await pipeline.stop()
print("session 2 stopped")

// Let the outbox drain (instant for the stub; network time for --real):
// poll until the session 2 end note lands in the file.
let vttPollURL = noteFolder.appending(path: "transcript.vtt")
for _ in 0..<120 {
    if let text = try? String(contentsOf: vttPollURL, encoding: .utf8),
        text.contains("NOTE session 2 end")
    {
        break
    }
    try await Task.sleep(for: .milliseconds(500))
}

// --- Validation ---------------------------------------------------------
let vttURL = noteFolder.appending(path: "transcript.vtt")
let transcript = try String(contentsOf: vttURL, encoding: .utf8)
print("\n--- transcript.vtt ---\n\(transcript)\n----------------------")

let document: VTTDocument
do {
    document = try VTTParser.parse(transcript)
} catch {
    fail("parse", "\(error)")
}

var cues: [(index: Int, start: Double, end: Double, speaker: String)] = []
var gaps = 0
var sessionStarts: [Int] = []
var sessionEnds: [Int] = []
for entry in document.entries {
    switch entry {
    case .cue(let index, let start, let end, let speaker, let text, _):
        cues.append((index, start, end, speaker))
        _ = text
        if useRealTranscriber {
            guard text != "[transcription arrives in M3]", text != "[inaudible]" else {
                fail("cue", "cue \(index) has no real transcription: \(text)")
            }
            print("cue \(index) [\(speaker)]: \(text)")
        } else {
            guard text == SilentTranscriber.text else {
                fail("cue", "unexpected stub text: \(text)")
            }
        }
    case .gap: gaps += 1
    case .sessionStart(let n, _, _): sessionStarts.append(n)
    case .sessionEnd(let n, _, _): sessionEnds.append(n)
    }
}

guard sessionStarts == [1, 2], sessionEnds == [1, 2] else {
    fail("sessions", "starts \(sessionStarts), ends \(sessionEnds)")
}
print("PASS sessions: 1 and 2 both opened and closed")

guard cues.count >= 2 else { fail("cues", "expected ≥ 2 cues, got \(cues.count)") }
guard cues.map(\.index) == Array(1...cues.count) else {
    fail("cues", "indices not gapless: \(cues.map(\.index))")
}
for (a, b) in zip(cues, cues.dropFirst()) where a.end > b.start {
    fail("cues", "overlap: cue \(a.index) ends \(a.end), cue \(b.index) starts \(b.start)")
}
print("PASS cues: \(cues.count) cues, gapless indices, disjoint and ordered")

let speakers = Set(cues.map(\.speaker))
let session1End = Double(session1.count) / 16000
let hasSession2Cue = cues.contains { $0.start >= session1End - 0.1 }
guard hasSession2Cue else { fail("resume", "no cue in session 2's time range") }
print("PASS resume: session 2 produced a cue past \(String(format: "%.2f", session1End)) s")

// The 7 s mid-session pause is not uploaded (R3 flushes at 2 s, R6 trims
// all but ~1 s of pre-roll). Since the v2 algorithm no NOTE gap is
// written: the gap shows only in the cue timestamps.
guard gaps == 0 else { fail("gap", "v2 writes no NOTE gap, got \(gaps)") }
let session1Cues = cues.filter { $0.end <= session1End + 0.01 }
let widestPause = zip(session1Cues, session1Cues.dropFirst()).map { $1.start - $0.end }.max() ?? 0
guard widestPause >= 3 else {
    fail("gap", String(format: "the 7 s pause left only %.2f s between cues", widestPause))
}
print(String(format: "PASS gap: %.2f s between cues across the 7 s pause", widestPause))

// Two different synthesized voices in session 1: two speaker slots.
let session1Speakers = Set(session1Cues.map(\.speaker))
guard session1Speakers.count >= 2 else {
    fail("speakers", "session 1 has one speaker label: \(session1Speakers.sorted())")
}
print("PASS speakers: session 1 labels \(session1Speakers.sorted()), all \(speakers.sorted())")

let probe = try OpusWebMDecoder(fileURL: noteFolder.appending(path: "audio.webm"))
let expectedMs = (session1.count + session2.count) / 16
guard abs(Int(probe.endMilliseconds) - expectedMs) <= 20 else {
    fail("audio", "audio.webm ends at \(probe.endMilliseconds) ms, expected ~\(expectedMs) ms")
}
print("PASS audio: audio.webm spans \(probe.endMilliseconds) ms across both sessions")

let state = try NoteRecordingState.load(noteFolder: noteFolder)
guard state.sessionCount == 2, state.activeSession == nil,
    state.nextCueIndex == cues.count + 1
else {
    fail("state", "\(state)")
}
print("PASS state: sessionCount 2, nextCueIndex \(state.nextCueIndex), no active session")

// Keep the evidence.
let evidenceDir = URL(filePath: "docs/verification/2026-07-16-m2-recording")
if FileManager.default.fileExists(atPath: evidenceDir.path) {
    try? transcript.write(
        to: evidenceDir.appending(path: "headless-real-model-transcript.vtt"),
        atomically: true, encoding: .utf8)
}
print("OVERALL: PASS")
