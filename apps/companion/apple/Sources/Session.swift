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
        preconditionFailure("Invalid companion event")
      }
      defer { fm_frame_free(result) }
      var frame = try JSONDecoder().decode(
        Frame.self, from: Data(bytes: result, count: strlen(result)))
      if frame.view.receipts == nil { frame.view.receipts = previous?.receipts }
      return frame
    } catch { preconditionFailure("Companion binding mismatch: \(error)") }
  }

  func closest(to date: Date) -> CLLocation? {
    guard case .matched(let fix) = dispatch(.match(time: date)).effects.first else { return nil }
    return fix?.location
  }
}

private struct Options: Encodable {
  let folder = Library.folder.path
  let name: String
  let camera: String?
  let guid: [UInt8]
  let liveOnly: Bool
  let liveKey: [UInt8]?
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
          worker.send(.refresh)
          return true
        }
        return autoreleasepool {
          worker.publish(Data(bytes: json, count: strlen(json)), publication)
        }
      }
    } catch { send(.failure(message: error.localizedDescription)) }
  }
  private func publish(_ data: Data, _ publication: UnsafeMutableRawPointer) -> Bool {
    do {
      let delivery = try JSONDecoder().decode(Delivery.self, from: data)
      try Library.save(delivery, core: core, publication: publication)
      #if DEBUG && targetEnvironment(simulator)
        // Exercise relaunch between PhotoKit's commit and the receiver's acknowledgment.
        if UserDefaults.standard.bool(forKey: "LiveTestPeer"),
          UserDefaults.standard.bool(forKey: "InterruptAfterSave")
        {
          _exit(0)
        }
      #endif
      return true
    } catch {
      send(.failure(message: error.localizedDescription))
      return false
    }
  }
}

// System handles stay native. Crux decides when an import starts and ends.
@MainActor final class TransferRuntime {
  private(set) var request: UInt64?
  #if os(iOS)
    private var task = UIBackgroundTaskIdentifier.invalid
  #else
    private var activity: NSObjectProtocol?
  #endif

  func begin(_ id: UInt64, expired: @escaping (UInt64) -> Void) {
    if let request { end(request) }
    request = id
    #if os(iOS)
      task = UIApplication.shared.beginBackgroundTask(withName: "Save camera photos") {
        [weak self] in
        guard let self, self.request == id else { return }
        self.end(id)
        expired(id)
      }
      if task == .invalid {
        request = nil
        expired(id)
      }
    #else
      activity = ProcessInfo.processInfo.beginActivity(
        options: .userInitiatedAllowingIdleSystemSleep, reason: "Save camera photos")
    #endif
  }

  func end(_ id: UInt64) {
    guard request == id else { return }
    request = nil
    #if os(iOS)
      if task != .invalid {
        UIApplication.shared.endBackgroundTask(task)
        task = .invalid
      }
    #else
      if let activity { ProcessInfo.processInfo.endActivity(activity) }
      activity = nil
    #endif
  }
}

@MainActor final class Session: ObservableObject {
  @Published private(set) var view: AppView
  let assets = PhotoAdapter()
  private let core: AppCore
  private let location = LocationAdapter()
  private let recipes: RecipeFiles = {
    #if DEBUG && targetEnvironment(simulator)
      if let id = UserDefaults.standard.string(forKey: "TestRecipeLibrary").flatMap(
        UUID.init(uuidString:))
      {
        return RecipeFiles(folder: URL.cachesDirectory.appending(path: id.uuidString))
      }
    #endif
    return RecipeFiles()
  }()
  func recipe(_ event: RecipeEvent) { send(.recipes(event: event)) }
  func importRecipe(_ url: URL) { Task { recipe(await recipes.read(url)) } }
  private let runtime = TransferRuntime()
  private var worker: Worker?
  private let defaults = UserDefaults.standard
  private let guid: UUID
  private var pairing: TransferPairing?
  let entry = PairingEntry()
  private var phonePair: TransferPairing { TransferPairing(account: "hotspot-" + guid.uuidString) }
  private var resumeKey: String? = "receive"

  private var pending: [Input] = []
  private var dispatching = false

  init() {
    let app = AppCore()
    core = app
    view = app.dispatch(.refresh).view
    guid = defaults.string(forKey: "guid").flatMap(UUID.init(uuidString:)) ?? UUID()
    defaults.set(guid.uuidString, forKey: "guid")
    location.send = { [weak self] in self?.send($0) }
    assets.send = { [weak self] in self?.send($0) }
  }
  private var suspends: Bool {
    #if os(iOS)
      true
    #else
      false
    #endif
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
    send(.photoAccess(access: ReadAccess(access)))
  }
  func start() {
    reportPhotoAccess()
    #if os(iOS)
      UIDevice.current.isBatteryMonitoringEnabled = true
    #endif
    let profile: String?
    do {
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") {
          let pair = TransferPairing(account: "test-" + guid.uuidString)
          try pair.prepareTestPeer(in: URL.cachesDirectory.appending(path: "Peer"))
          pairing = pair
          resumeKey = nil
        }
      #endif
      if pairing == nil, hotspot, try phonePair.exists() {
        pairing = phonePair
        resumeKey = "pairedReceive"
      }
      profile = try pairing?.identity()
    } catch {
      send(.failure(message: "Couldn’t access the pairing key."))
      return
    }
    send(
      .launch(
        name: "FUJI-" + guid.uuidString.prefix(6),
        hotspot: hotspot, suspends: suspends, profile: profile,
        camera: defaults.string(forKey: "camera"),
        resume: defaults.bool(forKey: resumeKey ?? "receive")))
    #if DEBUG
      let index = defaults.integer(forKey: "ShowTab")
      if defaults.object(forKey: "ShowTab") != nil,
        view.destinations.indices.contains(index)
      {
        send(.navigate(tab: view.destinations[index].id))
      }
      #if targetEnvironment(simulator)
        if defaults.bool(forKey: "ShowPairing") {
          invoke("pair")
          if defaults.bool(forKey: "ShowTestCode") {
            entry.name = "Test Hotspot"
            entry.password = "test1234"
            invoke("showCode")
          }
        }
      #endif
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
    send(.activity(message: line))
  }
  func invoke(_ action: String, id: String? = nil, handle: UInt32? = nil) {
    send(.invoke(action: action, id: id, handle: handle))
  }
  func send(_ input: Input) {
    pending.append(input)
    guard !dispatching else { return }
    dispatching = true
    defer { dispatching = false }
    while !pending.isEmpty {
      let next = core.dispatch(pending.removeFirst(), previous: view)
      view = next.view
      for effect in next.effects { execute(effect) }
    }
  }

  private func execute(_ command: Operation) {
    switch command {
    case .loadRecipes:
      Task { recipe(await recipes.load()) }
    case .saveRecipes(let request, let content):
      Task { recipe(await recipes.save(request, content: content)) }
    case .renderCode(let request):
      let status = entry.render(for: phonePair)
      send(.pairingResult(request: request, status: status))
    case .clearCode:
      entry.clear()
    case .savePairing(let request):
      do {
        try entry.save(in: phonePair)
        let profile: String
        do {
          profile = try phonePair.identity()
        } catch {
          try phonePair.forget()
          throw error
        }
        pairing = phonePair
        resumeKey = "pairedReceive"
        send(.pairingResult(request: request, status: 0, profile: profile))
      } catch {
        send(.pairingResult(request: request, status: -3))
      }
    case .forgetPairing(let request):
      do {
        try pairing?.forget()
        pairing = nil
        defaults.removeObject(forKey: "pairedReceive")
        resumeKey = "receive"
        send(.pairingResult(request: request, status: 0))
      } catch {
        send(.pairingResult(request: request, status: -3))
      }
    case .beginTransfer(let request):
      runtime.begin(request) { [weak self] id in self?.send(.transferExpired(request: id)) }
    case .endTransfer(let request):
      runtime.end(request)
    case .loadHistory(let retry):
      Task {
        let app = core
        await Task.detached(priority: .utility) {
          fm_restore_history(app.pointer, Library.folder.path, retry) { asset in
            let access = PHPhotoLibrary.authorizationStatus(for: .readWrite)
            guard let asset, access == .authorized || access == .limited else { return false }
            return PHAsset.fetchAssets(
              withLocalIdentifiers: [String(cString: asset)], options: nil
            ).firstObject != nil
          }
        }.value
        send(.refresh)
        #if DEBUG
          if defaults.bool(forKey: "ShowPhoto"), let first = view.history.first {
            invoke("open", id: first.id)
            if defaults.bool(forKey: "ShowInfo") { invoke("info") }
          }
        #endif
      }
    case .preferences(let camera, let resume):
      if pairing == nil {
        defaults.set(camera, forKey: "camera")
      }
      if let resumeKey { defaults.set(resume, forKey: resumeKey) }
    case .authorizePhotos(let run):
      Task {
        let result = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
        send(
          .permission(
            run: run,
            granted: result == .authorized || result == .limited))
      }
    case .receive(let run, let live, let camera):
      if camera == nil || live { requestLocalNetworkAccess() }
      var key: [UInt8]?
      if live {
        do {
          guard let pairing else { throw CocoaError(.fileNoSuchFile) }
          key = try pairing.key()
        } catch {
          send(.failure(message: error.localizedDescription))
          send(.ended(run: run))
          return
        }
      }
      let options = Options(
        name: view.destination, camera: camera,
        guid: withUnsafeBytes(of: guid.uuid) { Array($0) }, liveOnly: live, liveKey: key)
      let receiver = Worker(core: core) { [weak self] event in
        DispatchQueue.main.async { self?.send(event) }
      }
      worker = receiver
      DispatchQueue.global(qos: .utility).async { [weak self] in
        receiver.run(options)
        DispatchQueue.main.async {
          self?.worker = nil
          self?.send(.ended(run: run))
        }
      }
      #if DEBUG
        if camera != nil && defaults.bool(forKey: "BrowseNext") { invoke("choose") }
      #endif
    case .stop: if let worker { fm_receiver_stop(worker.token) }
    case .gallery(let input):
      guard let worker, let data = try? JSONEncoder().encode(input),
        fm_gallery_action(worker.token, String(decoding: data, as: UTF8.self))
      else {
        send(.failure(message: "Camera is busy."))
        return
      }
    case .authorizeLocation: location.request()
    case .track(let enabled): location.track(enabled)
    case .matched: break
    case .cancelFetch: assets.reset()
    case .authorizeRead(let request):
      Task {
        let access = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
        send(.photoAccess(access: ReadAccess(access), request: request))
      }
    case .fetch(let request, let id): assets.fetch(request, id: id)
    case .setLocation(let request, let id, let point):
      assets.setLocation(request, id: id, point: point)
    case .openUrl(let url):
      #if os(macOS)
        NSWorkspace.shared.open(url)
      #else
        UIApplication.shared.open(url)
      #endif
    }
  }
}
