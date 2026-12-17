// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// Mux rgb8 frames (and an optional s16le PCM track) into an H.264/AAC MP4,
// or extract evenly spaced PNG frames from an existing MP4.
// Invoked by the Rust video path so the app does not need ffmpeg installed.
//
// usage: video-mux <rgb-in> <mp4-out> <width> <height> <fps> <frames>
//                  [<pcm-in> <sample-rate> <channels>]
//        video-mux extract <mp4-in> <out-prefix> <count>

import AVFoundation
import CoreMedia
import CoreImage
import CoreVideo
import Foundation
import ImageIO

struct MuxError: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

let args = CommandLine.arguments
func number(_ index: Int) throws -> Int {
    guard index < args.count, let value = Int(args[index]), value > 0 else {
        throw MuxError("invalid numeric argument at \(index)")
    }
    return value
}

// Extract three frames from an MP4 as PNGs written to <out-prefix>-{0,1,2}.png:
// first frame, first frame at/after half the duration, and the last frame. The
// 18+ content check uses this to sample videos the provider returned as finished
// MP4 bytes, which carry no rgb frame data.
//
// 顺序解码而不是 AVAssetImageGenerator 定位抽帧：实测后者对 AVAssetWriter 产出的
// H.264 一律返回首帧（actualTime 恒为 0），顺序 reader 的 pts 才是对的。
func extractFrames(movie: String, prefix: String, count: Int) throws {
    guard count > 0 else {
        throw MuxError("extract count must be positive")
    }
    let asset = AVURLAsset(url: URL(fileURLWithPath: movie))
    guard let track = asset.tracks(withMediaType: .video).first else {
        throw MuxError("movie has no video track")
    }
    let duration = CMTimeGetSeconds(asset.duration)
    guard duration.isFinite, duration > 0 else {
        throw MuxError("movie duration unknown")
    }
    let reader = try AVAssetReader(asset: asset)
    let output = AVAssetReaderTrackOutput(
        track: track,
        outputSettings: [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA])
    reader.add(output)
    guard reader.startReading() else {
        throw MuxError(reader.error?.localizedDescription ?? "reader failed to start")
    }
    let context = CIContext()
    var first: CGImage?
    var middle: CGImage?
    var last: CGImage?
    while let sample = output.copyNextSampleBuffer() {
        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sample) else { continue }
        let rect = CGRect(
            x: 0,
            y: 0,
            width: CVPixelBufferGetWidth(pixelBuffer),
            height: CVPixelBufferGetHeight(pixelBuffer))
        if let image = context.createCGImage(CIImage(cvPixelBuffer: pixelBuffer), from: rect) {
            if first == nil {
                first = image
            }
            if middle == nil,
               CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sample)) >= duration * 0.5 {
                middle = image
            }
            last = image
        }
    }
    reader.cancelReading()
    guard let first = first else {
        throw MuxError("movie decoded no frames")
    }
    // 取样点不足时重复首帧占位，保持 <prefix>-{0,1,2} 的文件契约。
    for (index, image) in [first, middle ?? first, last ?? first].enumerated() {
        let data = CFDataCreateMutable(nil, 0)!
        guard
            let destination = CGImageDestinationCreateWithData(data, "public.png" as CFString, 1, nil)
        else {
            throw MuxError("png destination unavailable")
        }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else {
            throw MuxError("png encode failed")
        }
        try (data as Data).write(to: URL(fileURLWithPath: "\(prefix)-\(index).png"))
    }
}

if args.count >= 5, args[1] == "extract" {
    do {
        try extractFrames(movie: args[2], prefix: args[3], count: try number(4))
    } catch {
        FileHandle.standardError.write(("\(error)\n").data(using: .utf8)!)
        exit(1)
    }
    exit(0)
}

do {
    guard args.count >= 7 else {
        throw MuxError("usage: video-mux <rgb-in> <mp4-out> <width> <height> <fps> <frames> [pcm rate channels]")
    }
    let input = args[1]
    let output = args[2]
    let width = try number(3)
    let height = try number(4)
    let fps = try number(5)
    let frames = try number(6)
    guard width % 2 == 0, height % 2 == 0 else {
        throw MuxError("video dimensions must be even: \(width)x\(height)")
    }
    let rgb = try Data(contentsOf: URL(fileURLWithPath: input))
    let expected = frames * width * height * 3
    guard rgb.count == expected else {
        throw MuxError("rgb length mismatch: expected \(expected), got \(rgb.count)")
    }

    var audioData: Data?
    var sampleRate = 24_000
    var channels = 1
    if args.count >= 10 {
        let candidate = try Data(contentsOf: URL(fileURLWithPath: args[7]))
        sampleRate = try number(8)
        channels = try number(9)
        if channels <= 2, candidate.count % (channels * 2) == 0 {
            audioData = candidate
        } else {
            audioData = nil
        }
    }

    let url = URL(fileURLWithPath: output)
    try? FileManager.default.removeItem(at: url)
    let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
    defer {
        if writer.status == .writing { writer.cancelWriting() }
    }

    let videoSettings: [String: Any] = [
        AVVideoCodecKey: AVVideoCodecType.h264,
        AVVideoWidthKey: width,
        AVVideoHeightKey: height,
    ]
    let videoInput = AVAssetWriterInput(mediaType: .video, outputSettings: videoSettings)
    videoInput.expectsMediaDataInRealTime = false
    let attributes: [String: Any] = [
        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
        kCVPixelBufferWidthKey as String: width,
        kCVPixelBufferHeightKey as String: height,
        kCVPixelBufferIOSurfacePropertiesKey as String: [:],
    ]
    let adaptor = AVAssetWriterInputPixelBufferAdaptor(
        assetWriterInput: videoInput,
        sourcePixelBufferAttributes: attributes)
    guard writer.canAdd(videoInput) else {
        throw MuxError("encoder rejected \(width)x\(height)")
    }
    writer.add(videoInput)

    var audioInput: AVAssetWriterInput?
    if let audio = audioData, !audio.isEmpty {
        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatMPEG4AAC,
            AVSampleRateKey: sampleRate,
            AVNumberOfChannelsKey: channels,
        ]
        let input = AVAssetWriterInput(mediaType: .audio, outputSettings: settings)
        input.expectsMediaDataInRealTime = false
        if writer.canAdd(input) {
            writer.add(input)
            audioInput = input
        }
    }

    guard writer.startWriting() else {
        throw MuxError(writer.error?.localizedDescription ?? "writer failed to start")
    }
    writer.startSession(atSourceTime: .zero)

    if let audio = audioData, let input = audioInput {
        try appendAudio(audio, sampleRate: sampleRate, channels: channels, to: input, writer: writer)
    }

    try rgb.withUnsafeBytes { raw in
        guard let base = raw.bindMemory(to: UInt8.self).baseAddress else {
            throw MuxError("rgb buffer is empty")
        }
        for index in 0..<frames {
            try autoreleasepool {
                try waitReady(videoInput, writer: writer)
                let buffer = try pixelBuffer(index: index, source: base,
                                             width: width, height: height, adaptor: adaptor)
                let time = CMTime(value: CMTimeValue(index) * 600 / CMTimeValue(fps),
                                  timescale: 600)
                guard adaptor.append(buffer, withPresentationTime: time) else {
                    throw MuxError(writer.error?.localizedDescription ?? "append frame failed")
                }
            }
        }
    }
    videoInput.markAsFinished()
    audioInput?.markAsFinished()

    let done = DispatchSemaphore(value: 0)
    writer.finishWriting { done.signal() }
    let deadline = Date().addingTimeInterval(300)
    while done.wait(timeout: .now() + 0.05) == .timedOut {
        if Date() >= deadline {
            writer.cancelWriting()
            throw MuxError("mux timed out")
        }
    }
    guard writer.status == .completed else {
        throw MuxError(writer.error?.localizedDescription ?? "mux failed")
    }
} catch {
    FileHandle.standardError.write(("\(error)\n").data(using: .utf8)!)
    exit(1)
}

func waitReady(_ input: AVAssetWriterInput, writer: AVAssetWriter) throws {
    var spins = 0
    while !input.isReadyForMoreMediaData {
        if writer.status == .failed {
            throw MuxError(writer.error?.localizedDescription ?? "writer failed")
        }
        Thread.sleep(forTimeInterval: 0.002)
        spins += 1
        if spins > 60_000 { throw MuxError("encoder stalled") }
    }
}

func pixelBuffer(
    index: Int,
    source: UnsafePointer<UInt8>,
    width: Int,
    height: Int,
    adaptor: AVAssetWriterInputPixelBufferAdaptor
) throws -> CVPixelBuffer {
    guard let pool = adaptor.pixelBufferPool else {
        throw MuxError("no pixel buffer pool")
    }
    var buffer: CVPixelBuffer?
    guard CVPixelBufferPoolCreatePixelBuffer(kCFAllocatorDefault, pool, &buffer) == kCVReturnSuccess,
          let pixelBuffer = buffer
    else {
        throw MuxError("cannot allocate pixel buffer")
    }
    CVPixelBufferLockBaseAddress(pixelBuffer, [])
    defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, []) }
    guard let base = CVPixelBufferGetBaseAddress(pixelBuffer) else {
        throw MuxError("pixel buffer is not writable")
    }
    let stride = CVPixelBufferGetBytesPerRow(pixelBuffer)
    let destination = base.assumingMemoryBound(to: UInt8.self)
    let frame = source.advanced(by: index * width * height * 3)
    for y in 0..<height {
        var src = frame.advanced(by: y * width * 3)
        var dst = destination.advanced(by: y * stride)
        for _ in 0..<width {
            dst[0] = src[2]
            dst[1] = src[1]
            dst[2] = src[0]
            dst[3] = 255
            src += 3
            dst += 4
        }
    }
    return pixelBuffer
}

func appendAudio(
    _ pcm: Data,
    sampleRate: Int,
    channels: Int,
    to input: AVAssetWriterInput,
    writer: AVAssetWriter
) throws {
    defer { input.markAsFinished() }
    let bytesPerFrame = channels * 2
    let frames = pcm.count / bytesPerFrame
    guard frames > 0 else { return }
    var asbd = AudioStreamBasicDescription(
        mSampleRate: Float64(sampleRate),
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked,
        mBytesPerPacket: UInt32(bytesPerFrame),
        mFramesPerPacket: 1,
        mBytesPerFrame: UInt32(bytesPerFrame),
        mChannelsPerFrame: UInt32(channels),
        mBitsPerChannel: 16,
        mReserved: 0)
    var layout = AudioChannelLayout()
    layout.mChannelLayoutTag = channels == 1
        ? kAudioChannelLayoutTag_Mono
        : kAudioChannelLayoutTag_Stereo
    var formatDescription: CMAudioFormatDescription?
    let status = withUnsafePointer(to: &layout) { pointer in
        CMAudioFormatDescriptionCreate(
            allocator: kCFAllocatorDefault,
            asbd: &asbd,
            layoutSize: MemoryLayout<AudioChannelLayout>.size,
            layout: pointer,
            magicCookieSize: 0,
            magicCookie: nil,
            extensions: nil,
            formatDescriptionOut: &formatDescription)
    }
    guard status == noErr, let formatDescription else {
        throw MuxError("audio format rejected (\(status))")
    }
    var blockBuffer: CMBlockBuffer?
    let blockStatus = CMBlockBufferCreateWithMemoryBlock(
        allocator: kCFAllocatorDefault,
        memoryBlock: nil,
        blockLength: pcm.count,
        blockAllocator: kCFAllocatorDefault,
        customBlockSource: nil,
        offsetToData: 0,
        dataLength: pcm.count,
        flags: 0,
        blockBufferOut: &blockBuffer)
    guard blockStatus == kCMBlockBufferNoErr, let blockBuffer else {
        throw MuxError("audio buffer rejected (\(blockStatus))")
    }
    let copyStatus = pcm.withUnsafeBytes { raw -> OSStatus in
        guard let base = raw.baseAddress else { return -1 }
        return CMBlockBufferReplaceDataBytes(
            with: base,
            blockBuffer: blockBuffer,
            offsetIntoDestination: 0,
            dataLength: pcm.count)
    }
    guard copyStatus == noErr else {
        throw MuxError("audio copy failed (\(copyStatus))")
    }
    var sample: CMSampleBuffer?
    let sampleStatus = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
        allocator: kCFAllocatorDefault,
        dataBuffer: blockBuffer,
        formatDescription: formatDescription,
        sampleCount: frames,
        presentationTimeStamp: .zero,
        packetDescriptions: nil,
        sampleBufferOut: &sample)
    guard sampleStatus == noErr, let sample else {
        throw MuxError("audio sample rejected (\(sampleStatus))")
    }
    try waitReady(input, writer: writer)
    guard input.append(sample) else {
        throw MuxError(writer.error?.localizedDescription ?? "append audio failed")
    }
}
