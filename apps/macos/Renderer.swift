import AppKit

typealias Fields = [String: Any]
struct Reply {
  let info: Fields
  let payload: Data
}

/// The renderer process ended or stopped answering. The tab can start another one.
struct RendererStopped: LocalizedError {
  var errorDescription: String? { "The page renderer stopped." }
}

// Pipe operations are serialized on queue. Process termination can interrupt a blocked read.
final class Renderer: @unchecked Sendable {
  private let queue = DispatchQueue(label: "Webly renderer")
  private let process = Process()
  var isRunning: Bool { process.isRunning }
  private let input = Pipe(), output = Pipe()
  #if LOCAL_TEST
    /// Everything this process was told, except for the pages themselves.
    @MainActor private(set) var told: [String] = []
  #endif
  /// The page renderer, or the picture decoder, which speaks the same way.
  init(_ program: String = "webly-worker") throws {
    process.executableURL = Bundle.main.executableURL!.deletingLastPathComponent()
      .appendingPathComponent(program)
    // Both confine themselves before they read anything (crates/worker/src/sandbox.rs).
    // Do not hand them the folder or the variables Webly was started with either.
    process.currentDirectoryURL = URL(fileURLWithPath: "/")
    process.environment = ProcessInfo.processInfo.environment.filter { $0.key == "WEBLY_FONT" }
    process.standardInput = input
    process.standardOutput = output
    try process.run()
  }
  func stop() { if process.isRunning { process.terminate() } }
  deinit { stop() }
  private func read(_ n: Int) throws -> Data {
    // Straight into one buffer: frames for dense screens are tens of megabytes.
    var data = Data(count: n)
    let pipe = output.fileHandleForReading.fileDescriptor
    try data.withUnsafeMutableBytes { buffer in
      var done = 0
      while done < n {
        let got = Darwin.read(pipe, buffer.baseAddress! + done, n - done)
        if got < 0 && errno == EINTR { continue }
        guard got > 0 else { throw CocoaError(.fileReadCorruptFile) }
        done += got
      }
    }
    return data
  }
  private func frame(_ max: Int) throws -> Data {
    let len = try read(4).withUnsafeBytes {
      Int(UInt32(littleEndian: $0.loadUnaligned(as: UInt32.self)))
    }
    guard len <= max else { throw CocoaError(.fileReadTooLarge) }
    return try read(len)
  }
  /// On the main actor up to the queue, so that keys reach the page in the order they were typed.
  @MainActor func request(
    _ q: Fields, _ body: Data = Data(), seconds: Double = 15
  ) async throws -> Reply {
    #if LOCAL_TEST
      told.append(String(describing: q))
    #endif
    return try await withCheckedThrowingContinuation { continuation in
      queue.async { [self] in
        do {
          let json = try JSONSerialization.data(withJSONObject: q)
          guard json.count <= 65536, body.count <= 8 << 20 else {
            throw CocoaError(.fileWriteUnknown)
          }
          #if LOCAL_TEST
            if q["op"] as? String == "load", q["unsupported"] == nil,
              (q["url"] as? String)?.hasSuffix("/crash") == true
            {
              stop()
            }
            if q["op"] as? String == "picture", body == Data("stop".utf8) { stop() }
          #endif
          guard process.isRunning else { throw RendererStopped() }
          // A pathological layout must not permanently block this tab's queue.
          let timeout = DispatchWorkItem { [weak self] in self?.stop() }
          DispatchQueue.global().asyncAfter(deadline: .now() + seconds, execute: timeout)
          defer { timeout.cancel() }
          do {
            for d in [json, body] {
              var length = UInt32(d.count).littleEndian
              try input.fileHandleForWriting.write(contentsOf: Data(bytes: &length, count: 4))
              if !d.isEmpty { try input.fileHandleForWriting.write(contentsOf: d) }
            }
            guard let info = try JSONSerialization.jsonObject(with: frame(2 << 20)) as? Fields
            else {
              throw CocoaError(.fileReadCorruptFile)
            }
            continuation.resume(returning: Reply(info: info, payload: try frame(128 << 20)))
          } catch {
            // The pipes are out of step after any failure here, even if the process survived.
            stop()
            throw RendererStopped()
          }
        } catch { continuation.resume(throwing: error) }
      }
    }
  }
}
