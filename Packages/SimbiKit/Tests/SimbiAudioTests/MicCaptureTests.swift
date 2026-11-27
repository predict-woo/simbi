import AVFoundation
import Foundation
import ObjCExceptionCatcher
import Testing

@testable import SimbiAudio

@Suite("MicCapture tap format and exception safety")
struct MicCaptureTests {
    private func format(rate: Double, channels: AVAudioChannelCount = 1) -> AVAudioFormat {
        AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: channels, interleaved: false)!
    }

    @Test("a client format that agrees with the hardware rate is used as is")
    func agreeingFormat() throws {
        let client = format(rate: 48_000, channels: 2)
        let tap = try #require(MicCapture.tapFormat(hardware: format(rate: 48_000, channels: 2), client: client))
        #expect(tap == client)
    }

    /// The 2026-11-27 crash: the selected mic ran at 48 kHz while the input
    /// node still reported the previous Bluetooth default's 24 kHz.
    @Test("a stale client rate is replaced by the hardware rate, keeping the client layout")
    func staleClientRate() throws {
        let tap = try #require(
            MicCapture.tapFormat(hardware: format(rate: 48_000), client: format(rate: 24_000)))
        #expect(tap.sampleRate == 48_000)
        #expect(tap.channelCount == 1)
        #expect(tap.commonFormat == .pcmFormatFloat32)
        #expect(!tap.isInterleaved)
    }

    @Test("a stale multichannel client format keeps its channel layout")
    func staleMultichannel() throws {
        let layout = AVAudioChannelLayout(layoutTag: kAudioChannelLayoutTag_DiscreteInOrder | 4)!
        let client = AVAudioFormat(
            commonFormat: .pcmFormatFloat32, sampleRate: 44_100, interleaved: false, channelLayout: layout)
        let tap = try #require(MicCapture.tapFormat(hardware: format(rate: 96_000), client: client))
        #expect(tap.sampleRate == 96_000)
        #expect(tap.channelCount == 4)
    }

    @Test("no hardware format means no tap format")
    func noHardware() {
        #expect(MicCapture.tapFormat(hardware: AVAudioFormat(), client: format(rate: 48_000)) == nil)
    }

    @Test("an Objective-C exception becomes a Swift error carrying its reason")
    func catchesObjCException() {
        do {
            try SimbiObjC.catchException {
                NSException(
                    name: NSExceptionName("com.apple.coreaudio.avfaudio"),
                    reason: "required condition is false: format.sampleRate == hwFormat.sampleRate",
                    userInfo: nil
                ).raise()
            }
            Issue.record("expected the exception to come back as an error")
        } catch {
            let nsError = error as NSError
            #expect(nsError.domain == SimbiObjCExceptionDomain)
            #expect(nsError.localizedDescription.contains("format.sampleRate == hwFormat.sampleRate"))
        }
    }

    @Test("a block that doesn't raise runs once and doesn't throw")
    func passesThrough() throws {
        var runs = 0
        try SimbiObjC.catchException { runs += 1 }
        #expect(runs == 1)
    }
}
