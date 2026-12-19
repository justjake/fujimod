import CompanionTypes
import CoreLocation

// Only the main actor processes events and resolves requests. The receiver borrows
// the retained handle for its separate transfer store, never the Crux event loop.
final class AppCore: @unchecked Sendable {
  let pointer: UnsafeMutableRawPointer
  init(studio: Bool = false) {
    pointer = fm_new(studio)!
    fm_thumbnail_folder(pointer, URL.cachesDirectory.appending(path: "com.fujimod.companion/Review").path)
  }
  deinit { fm_free(pointer) }

  private func take(_ buffer: FMBytes) -> [UInt8] {
    defer { fm_release(buffer) }
    precondition(buffer.data != nil, "Crux rejected a binding call")
    return Array(UnsafeBufferPointer(start: buffer.data, count: buffer.length))
  }
  @MainActor func view() throws -> Screen {
    try Screen.bincodeDeserialize(input: take(fm_view(pointer)))
  }
  @MainActor func update(_ event: CompanionTypes.Event) throws -> [Request] {
    let bytes = try event.bincodeSerialize()
    return try [Request].bincodeDeserialize(input: take(fm_update(pointer, bytes, bytes.count)))
  }
  @MainActor func resolve(_ id: UInt32, _ bytes: [UInt8]) throws -> [Request] {
    try [Request].bincodeDeserialize(input: take(fm_resolve(pointer, id, bytes, bytes.count)))
  }
  func closest(to date: Date) -> CLLocation? {
    let buffer = fm_closest(pointer, date.timeIntervalSinceReferenceDate)
    guard buffer.data != nil else { return nil }
    return try? Fix.bincodeDeserialize(input: take(buffer)).location
  }
}

final class Worker: @unchecked Sendable {
  private var tracing = false
  #if DEBUG && targetEnvironment(simulator)
    let token = fm_receiver_new(UInt16(exactly: UserDefaults.standard.integer(forKey: "LiveTestPort")) ?? 0)!
  #else
    let token = fm_receiver_new(0)!
  #endif
  let core: AppCore
  let send: (Connect) -> Void
  init(core: AppCore, send: @escaping (Connect) -> Void) {
    self.core = core
    self.send = send
  }
  deinit { fm_receiver_free(token) }

  func run(destination: String, camera: String?, guid: UUID, key: [UInt8]?, address: String?) {
    let bytes = withUnsafeBytes(of: guid.uuid) { Array($0) }
    precondition(key == nil || key?.count == 32)
    tracing = key != nil && UserDefaults.standard.bool(forKey: "TraceDelivery")
    #if os(iOS)
    Diagnostics.shared.record("workerStart", ["paired": key == nil ? 0 : 1])
    #endif
    fm_receive(
      core.pointer, token, Library.folder.path, destination, camera, bytes, key, address, tracing,
      Unmanaged.passUnretained(self).toOpaque()
    ) { ptr, data, length, publication in
      guard let ptr else { return false }
      let worker = Unmanaged<Worker>.fromOpaque(ptr).takeUnretainedValue()
      guard let publication, let data else {
        worker.send(.refresh)
        return true
      }
      return autoreleasepool {
        do {
          let file = try CaptureFile.bincodeDeserialize(
            input: Array(UnsafeBufferPointer(start: data, count: length)))
          #if os(iOS)
          Diagnostics.shared.record("photosBegin")
          #endif
          try Library.save(file, core: worker.core, publication: publication)
          #if os(iOS)
          Diagnostics.shared.record("photosSaved")
          #endif
          if worker.tracing {
            UserDefaults.standard.set(Date().timeIntervalSince1970, forKey: "LastDelivery")
          }
          #if DEBUG && targetEnvironment(simulator)
            if UserDefaults.standard.bool(forKey: "LiveTestPeer"),
              UserDefaults.standard.bool(forKey: "InterruptAfterSave")
            {
              _exit(0)
            }
          #endif
          return true
        } catch {
          #if os(iOS)
          Diagnostics.shared.record("photosFailure", ["code": (error as NSError).code])
          #endif
          worker.send(.failure(error.localizedDescription))
          return false
        }
      }
    }
    #if os(iOS)
    Diagnostics.shared.record("workerEnd")
    #endif
    send(.ended)
  }
}
