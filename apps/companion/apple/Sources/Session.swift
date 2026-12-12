import Photos
import SwiftUI

struct Status: Decodable {
  enum Phase: String, Decodable {
    case idle, registering, registered, listening, connecting, browsing, importing, complete, failed
  }
  var phase: Phase = .idle
  var camera = ""
  var saved: UInt32 = 0
  var total: UInt32 = 0
  var fraction = 0.0
  var error = ""
  var choose = false
  var gallery: Gallery?
  struct Gallery: Decodable {
    struct Item: Decodable, Identifiable {
      let handle: UInt32
      let id: String
      let photo: Capture
      let saved: Bool
      let preview: Bool
    }
    let count: Int
    let page: Int
    let pages: Int
    let items: [Item]
    let selected: [String: Capture]
    let loading: Bool
  }
}

struct GalleryAction: Encodable {
  let action: String
  var handle: UInt32?
  var enabled: Bool?
}

private struct Options: Encodable {
  let folder = Library.folder.path
  let name: String
  let camera: String?
  let guid: [UInt8]
}

private final class Worker: @unchecked Sendable {
  let token = fm_receiver_new()!
  let track: Track
  let notify: (Status) -> Void
  let saved: (Receipt) -> Void
  let failed: (String) -> Void

  init(
    track: Track, notify: @escaping (Status) -> Void, saved: @escaping (Receipt) -> Void,
    failed: @escaping (String) -> Void
  ) {
    self.track = track
    self.notify = notify
    self.saved = saved
    self.failed = failed
  }
  deinit { fm_receiver_free(token) }
  func stop() { fm_receiver_stop(token) }
  func run(_ options: String) {
    fm_receive(token, options, Unmanaged.passUnretained(self).toOpaque()) { ptr, json in
      guard let ptr, let json else { return false }
      let worker = Unmanaged<Worker>.fromOpaque(ptr).takeUnretainedValue()
      return autoreleasepool {
        worker.accept(Data(bytes: json, count: strlen(json)))
      }
    }
  }
  private func accept(_ data: Data) -> Bool {
    let decoder = JSONDecoder()
    if let view = try? decoder.decode(Status.self, from: data) {
      DispatchQueue.main.async { self.notify(view) }
      return true
    }
    do {
      let receipt = try Library.save(decoder.decode(Delivery.self, from: data), track: track)
      DispatchQueue.main.async { self.saved(receipt) }
      return true
    } catch {
      let reason = error.localizedDescription
      DispatchQueue.main.async { self.failed(reason) }
      return false
    }
  }
}

final class Session: ObservableObject {
  let geotags = Geotags()
  let guid: UUID
  var name: String { "FUJI-" + guid.uuidString.prefix(6) }
  @Published private(set) var camera: String?
  @Published private(set) var status = Status()
  @Published private(set) var history = [Receipt]()
  @Published private(set) var log = [String]()
  @Published private(set) var issue: String?
  @Published private(set) var busy = false
  @Published private(set) var stopping = false
  private var worker: Worker?
  private let defaults = UserDefaults.standard
  private var started = false

  init() {
    guid = defaults.string(forKey: "guid").flatMap(UUID.init(uuidString:)) ?? UUID()
    defaults.set(guid.uuidString, forKey: "guid")
    camera = defaults.string(forKey: "camera")
    geotags.record = { [weak self] in self?.record($0) }
  }
  func start() {
    guard !started else { return }
    started = true
    UIDevice.current.isBatteryMonitoringEnabled = true
    record("Opened")
    DispatchQueue.global(qos: .utility).async {
      let previous = Library.history()
      DispatchQueue.main.async {
        let ids = Set(self.history.map(\.id))
        self.history += previous.filter { !ids.contains($0.id) }
      }
    }
    #if DEBUG
      if defaults.bool(forKey: "Geotag") { geotags.set(true) }
      if defaults.bool(forKey: "Register") {
        listen(register: true)
        return
      }
    #endif
    if camera != nil && defaults.bool(forKey: "receive") { listen(register: false) }
  }

  func record(_ event: String) {
    let level = UIDevice.current.batteryLevel
    let power = level < 0 ? "" : " · \(Int((level*100).rounded()))%"
    log.append("\(Date().ISO8601Format())  \(event)\(power)")
    if log.count > 1000 { log.removeFirst(100) }
  }
  func galleryAction(_ action: GalleryAction) {
    guard let worker, let message = try? JSONEncoder().encode(action) else { return }
    if !fm_gallery_action(worker.token, String(decoding: message, as: UTF8.self)) {
      issue = "Camera is busy."
    }
  }
  func stop() {
    stopping = true
    worker?.stop()
    defaults.set(false, forKey: "receive")
  }
  func listen(register: Bool) {
    guard !busy, register || camera != nil else { return }
    busy = true
    issue = nil
    if register {
      requestLocalNetworkAccess()
      begin(register: true)
      return
    }
    PHPhotoLibrary.requestAuthorization(for: .addOnly) { result in
      DispatchQueue.main.async {
        if self.stopping {
          self.finish()
          return
        }
        guard result == .authorized || result == .limited else {
          self.issue = "Allow FujiMod to add photos in Settings."
          self.finish()
          return
        }
        self.defaults.set(true, forKey: "receive")
        self.begin(register: false)
      }
    }
  }
  private func begin(register: Bool) {
    let options = Options(
      name: name, camera: register ? nil : camera,
      guid: withUnsafeBytes(of: guid.uuid) { Array($0) })
    guard let data = try? JSONEncoder().encode(options) else {
      issue = "Invalid destination"
      finish()
      return
    }
    let receiver = Worker(
      track: geotags.track, notify: { [weak self] in self?.update($0) },
      saved: { [weak self] receipt in
        self?.history.insert(receipt, at: 0)
        self?.record(receipt.tagged ? "Saved with location" : "Saved")
      }, failed: { [weak self] in self?.issue = $0 })
    worker = receiver
    DispatchQueue.global(qos: .utility).async { [weak self] in
      receiver.run(String(decoding: data, as: UTF8.self))
      DispatchQueue.main.async { [weak self] in self?.finish() }
    }
  }
  private func update(_ view: Status) {
    if view.phase != status.phase {
      record(view.phase == .complete ? "Complete (\(view.saved))" : view.phase.rawValue.capitalized)
    }
    if view.phase == .connecting { issue = nil }
    status = view
    #if DEBUG
      if view.phase == .listening && defaults.bool(forKey: "BrowseNext") && !view.choose {
        galleryAction(.init(action: "choose", enabled: true))
      }
    #endif
    if view.phase == .registered {
      camera = view.camera
      defaults.set(view.camera, forKey: "camera")
    }
    if view.phase == .failed && issue == nil { issue = view.error }
  }
  private func finish() {
    worker = nil
    busy = false
    let registered = status.phase == .registered && !stopping
    stopping = false
    status = Status()
    record("Receiver stopped")
    if registered { listen(register: false) }
  }
}

// Prompt during setup. Waiting for incoming unicast by itself doesn't request access.
// TN3179 recommends connecting UDP to a local address. No datagram is sent.
private func requestLocalNetworkAccess() {
  #if !targetEnvironment(simulator)
    var list: UnsafeMutablePointer<ifaddrs>?
    guard getifaddrs(&list) == 0, let first = list else { return }
    defer { freeifaddrs(first) }
    for item in sequence(first: first, next: { $0.pointee.ifa_next }) {
      let interface = item.pointee
      let required = UInt32(IFF_UP | IFF_BROADCAST)
      guard interface.ifa_flags & required == required,
        let address = interface.ifa_addr, address.pointee.sa_family == AF_INET
      else { continue }
      var local = address.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee }
      local.sin_port = UInt16(51540).bigEndian
      let fd = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP)
      guard fd >= 0 else { continue }
      defer { _ = close(fd) }
      withUnsafePointer(to: &local) { pointer in
        pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
          _ = Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
        }
      }
    }
  #endif
}
