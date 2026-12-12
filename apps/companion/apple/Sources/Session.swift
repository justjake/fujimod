import CoreLocation
import Photos
import SwiftUI

// The worker retains the same core as the UI. Only the main actor installs view snapshots.
final class AppCore: @unchecked Sendable {
  let pointer = fm_app_new()!
  deinit { fm_app_free(pointer) }

  func dispatch(_ event: Input, previous: AppView? = nil) -> Frame {
    do {
      let data = try JSONEncoder().encode(event)
      guard
        let result = fm_dispatch(
          pointer, String(decoding: data, as: UTF8.self), previous?.historyVersion ?? UInt64.max)
      else {
        preconditionFailure("Invalid companion event \(event.event)")
      }
      defer { fm_frame_free(result) }
      var frame = try JSONDecoder().decode(
        Frame.self, from: Data(bytes: result, count: strlen(result)))
      if frame.view.receipts == nil { frame.view.receipts = previous?.receipts }
      return frame
    } catch { preconditionFailure("Companion binding mismatch: \(error)") }
  }

  func closest(to date: Date) -> CLLocation? {
    dispatch(.init(event: "match", time: date)).effects.first?.fix?.location
  }
}

private struct Options: Encodable {
  let folder = Library.folder.path
  let name: String
  let camera: String?
  let guid: [UInt8]
}

private final class Worker: @unchecked Sendable {
  let token = fm_receiver_new()!
  let core: AppCore
  let send: (Input) -> Void
  init(core: AppCore, send: @escaping (Input) -> Void) {
    self.core = core
    self.send = send
  }
  deinit { fm_receiver_free(token) }
  func run(_ options: Options) {
    do {
      let data = try JSONEncoder().encode(options)
      fm_receive(
        core.pointer, token, String(decoding: data, as: UTF8.self),
        Unmanaged.passUnretained(self).toOpaque()
      ) { ptr, json, publication in
        guard let ptr, let json else { return false }
        let worker = Unmanaged<Worker>.fromOpaque(ptr).takeUnretainedValue()
        guard let publication else {
          worker.send(.init(event: "refresh"))
          return true
        }
        return autoreleasepool {
          worker.publish(Data(bytes: json, count: strlen(json)), publication)
        }
      }
    } catch { send(.init(event: "failure", message: error.localizedDescription)) }
  }
  private func publish(_ data: Data, _ publication: UnsafeMutableRawPointer) -> Bool {
    do {
      let delivery = try JSONDecoder().decode(Delivery.self, from: data)
      try Library.save(delivery, core: core, publication: publication)
      return true
    } catch {
      send(.init(event: "failure", message: error.localizedDescription))
      return false
    }
  }
}

@MainActor final class Session: ObservableObject {
  @Published private(set) var view: AppView
  let assets = PhotoAdapter()
  private let core: AppCore
  private let location = LocationAdapter()
  private var worker: Worker?
  private let defaults = UserDefaults.standard
  private let guid: UUID
  private var pending: [Input] = []
  private var dispatching = false

  init() {
    let app = AppCore()
    core = app
    view = app.dispatch(.init(event: "refresh")).view
    guid = defaults.string(forKey: "guid").flatMap(UUID.init(uuidString:)) ?? UUID()
    defaults.set(guid.uuidString, forKey: "guid")
    location.send = { [weak self] in self?.send($0) }
    assets.send = { [weak self] in self?.send($0) }
  }
  private var hotspot: Bool {
    #if os(iOS)
      UIDevice.current.userInterfaceIdiom == .phone
    #else
      false
    #endif
  }
  func reportPhotoAccess() {
    let access = PHPhotoLibrary.authorizationStatus(for: .readWrite)
    send(.init(event: "photoAccess", granted: access == .authorized || access == .limited))
  }
  func start() {
    reportPhotoAccess()
    #if os(iOS)
      UIDevice.current.isBatteryMonitoringEnabled = true
    #endif
    send(
      .init(
        event: "launch", name: "FUJI-" + guid.uuidString.prefix(6),
        hotspot: hotspot, camera: defaults.string(forKey: "camera"),
        resume: defaults.bool(forKey: "receive")))
    #if DEBUG
      let index = defaults.integer(forKey: "ShowTab")
      if defaults.object(forKey: "ShowTab") != nil,
        view.destinations.indices.contains(index)
      {
        send(.init(event: "navigate", tab: view.destinations[index].id))
      }
      if defaults.bool(forKey: "ShowImported") { invoke("imported") }
      if defaults.bool(forKey: "Geotag") { invoke("geotag") }
      if defaults.bool(forKey: "Register") { invoke("register") }
    #endif
  }
  func record(_ message: String) {
    var line = Date().ISO8601Format() + "  " + message
    #if os(iOS)
      let level = UIDevice.current.batteryLevel
      if level >= 0 { line += " · \(Int((level*100).rounded()))%" }
    #endif
    send(.init(event: "activity", message: line))
  }
  func invoke(_ action: String, id: String? = nil, handle: UInt32? = nil) {
    send(.init(event: "invoke", action: action, id: id, handle: handle))
  }
  func send(_ input: Input) {
    pending.append(input)
    guard !dispatching else { return }
    dispatching = true
    defer { dispatching = false }
    while !pending.isEmpty {
      let next = core.dispatch(pending.removeFirst(), previous: view)
      if view.detail?.id != next.view.detail?.id { assets.reset() }
      view = next.view
      for effect in next.effects { execute(effect) }
    }
  }

  private func execute(_ command: Operation) {
    switch command.effect {
    case .loadHistory:
      Task {
        let app = core
        await Task.detached(priority: .utility) {
          fm_restore_history(app.pointer, Library.folder.path)
        }.value
        send(.init(event: "refresh"))
        #if DEBUG
          if defaults.bool(forKey: "ShowPhoto"), let first = view.history.first {
            invoke("open", id: first.id)
          }
        #endif
      }
    case .preferences:
      defaults.set(command.camera, forKey: "camera")
      defaults.set(command.resume, forKey: "receive")
    case .authorizePhotos:
      Task {
        let result = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
        send(
          .init(
            event: "permission", run: command.run,
            granted: result == .authorized || result == .limited))
      }
    case .receive:
      if command.camera == nil { requestLocalNetworkAccess() }
      let options = Options(
        name: view.destination, camera: command.camera,
        guid: withUnsafeBytes(of: guid.uuid) { Array($0) })
      let receiver = Worker(core: core) { [weak self] event in
        DispatchQueue.main.async { self?.send(event) }
      }
      worker = receiver
      DispatchQueue.global(qos: .utility).async { [weak self] in
        receiver.run(options)
        DispatchQueue.main.async {
          self?.worker = nil
          self?.send(.init(event: "ended", run: command.run))
        }
      }
      #if DEBUG
        if command.camera != nil && defaults.bool(forKey: "BrowseNext") { invoke("choose") }
      #endif
    case .stop: if let worker { fm_receiver_stop(worker.token) }
    case .gallery:
      guard let worker, let data = try? JSONEncoder().encode(command.input),
        fm_gallery_action(worker.token, String(decoding: data, as: UTF8.self))
      else {
        send(.init(event: "failure", message: "Camera is busy."))
        return
      }
    case .authorizeLocation: location.request()
    case .track: location.track(command.enabled == true)
    case .matched: break
    case .cancelFetch: assets.reset()
    case .fetch, .setLocation:
      if let photo = view.detail { assets.execute(command, photo: photo.id) }
    case .openUrl:
      guard let url = command.url else { return }
      #if os(macOS)
        NSWorkspace.shared.open(url)
      #else
        UIApplication.shared.open(url)
      #endif
    }
  }
}
