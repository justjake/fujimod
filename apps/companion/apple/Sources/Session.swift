import CompanionTypes
import Photos
import SwiftUI

enum TransferMode: Hashable {
  case fujimod, pcAutoSave
}

@MainActor final class Session: ObservableObject {
  @Published private(set) var view: Screen
  private let core: AppCore
  private let defaults = UserDefaults.standard
  private var guid: UUID
  private let location = LocationAdapter()
  private let runtime = TransferRuntime()
  private var worker: Worker?
  @Published private(set) var hasQR = false
  // The control tracks the last tap while Crux drains the current receiver.
  // Repeated taps update the destination without submitting a second stop.
  @Published private var requestedMode: TransferMode?
  var switching: Bool { requestedMode != nil }
  var mode: TransferMode { requestedMode ?? (view.connection.paired ? .fujimod : .pcAutoSave) }
  var destination: String { "FUJI-" + guid.uuidString.prefix(6) }
  private var resumeQR = false
  private var interrupted: Connect?

  func selectMode(_ target: TransferMode) {
    guard hasQR, mode != target else { return }
    if switching { requestedMode = target; return }
    let current = view.connection
    guard current.enabled else { return }
    if current.paired { resumeQR = worker != nil }
    requestedMode = target
    if worker != nil {
      interrupted = current.status == "Registering" || current.camera == nil ? .register : .start
      connect(.stop)
    } else {
      if !current.canSetup { connect(.stop) }
      finishSwitch()
    }
  }

  private func finishSwitch() {
    guard let target = requestedMode else { return }
    let stock = target == .pcAutoSave
    let changed = stock == view.connection.paired
    if changed { connect(.selectStock(stock)) }
    let resume: Connect? = changed ? (!stock && resumeQR ? .start : nil) : interrupted
    interrupted = nil
    requestedMode = nil
    if let resume { connect(resume) }
  }
  private var pairing: TransferPairing
  let entry = PairingEntry()
  let assets = PhotoAdapter()
  private let files: RecipeFiles
  private var hasFix = false
  private var started = false
  private var clock: Task<Void, Never>?
  #if DEBUG
    func resetStudio() {
      guard view.canReset else { return }
      simulatedCurrent.removeAll()
      send(.resetStudio)
    }
    let studio: Bool
    @Published var outcome = Outcome.confirmed
    private var simulatedCurrent: [String: UInt64] = [:]
  #endif

  init() {
    #if DEBUG
      let scenario = UserDefaults.standard.string(forKey: "Studio")
      studio = scenario != nil
      core = AppCore(studio: scenario != nil)
      switch scenario {
      case "reject": outcome = .rejected
      case "timeout": outcome = .timedOut
      case "disconnect": outcome = .disconnected
      default: break
      }
    #else
      core = AppCore()
    #endif
    guid = defaults.string(forKey: "guid").flatMap(UUID.init(uuidString:)) ?? UUID()
    pairing = TransferPairing(account: "hotspot-" + guid.uuidString)
    #if DEBUG && targetEnvironment(simulator)
      if let id = defaults.string(forKey: "TestRecipeLibrary") {
        files = RecipeFiles(folder: URL.temporaryDirectory.appending(path: id))
      } else {
        files = RecipeFiles()
      }
    #else
      files = RecipeFiles()
    #endif
    view = try! core.view()
    location.send = { [weak self] in self?.connect($0) }
  }

  func start() {
    guard !started else { return }
    started = true
    Diagnostics.shared.start()
    #if DEBUG
      if studio { return }
    #endif
    do {
      let local = defaults.string(forKey: "guid").flatMap(UUID.init(uuidString:))
      let state = try PairingAnchor().resolve(local: local, receive: defaults.object(forKey: "pairedReceive") as? Bool)
      guid = state.guid
      pairing = TransferPairing(account: "hotspot-" + guid.uuidString)
      defaults.set(guid.uuidString, forKey: "guid")
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") {
          pairing = TransferPairing(account: "test-" + guid.uuidString)
          try pairing.prepareTestPeer(in: URL.cachesDirectory.appending(path: "Peer"))
        }
      #endif
      let profile = try pairing.exists() ? pairing.identity() : nil
      hasQR = profile != nil
      var resume = profile == nil ? defaults.bool(forKey: "receive") : state.receive
      Diagnostics.shared.record("pairingRestore", ["paired": profile == nil ? 0 : 1,
        "restored": local == nil ? 1 : 0, "enabled": resume ? 1 : 0])
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") { resume = defaults.bool(forKey: "receive") }
      #endif
      if let peer = defaults.string(forKey: "LastPeer") { connect(.restorePeer(peer)) }
      connect(
        .launch(
          Launch(
            camera: defaults.string(forKey: "camera"), paired: profile,
            resume: resume)))
    } catch {
      Diagnostics.shared.record("pairingError", ["code": (error as NSError).code])
      connect(.failure(error.localizedDescription))
    }
    #if DEBUG
      if defaults.object(forKey: "ShowTab") != nil,
        view.destinations.indices.contains(defaults.integer(forKey: "ShowTab"))
      {
        send(.navigate(view.destinations[defaults.integer(forKey: "ShowTab")].tab))
      }
      if defaults.bool(forKey: "ShowPairing") { connect(.pair) }
      if defaults.bool(forKey: "Geotag") { connect(.geotag) }
      if defaults.bool(forKey: "Register") { connect(.register) }
    #endif
  }
  func recipe(_ input: LibraryEvent) { send(.library(input)) }
  func connect(_ input: Connect) {
    if case .editAddress(let value) = input { defaults.set(value, forKey: "PCAddress") }
    send(.connection(input))
    if !view.connection.paired && view.connection.canSetup && view.connection.delivery.address.isEmpty,
      let saved = defaults.string(forKey: "PCAddress"), !saved.isEmpty {
      send(.connection(.editAddress(saved)))
    }
  }
  func importRecipe(_ url: URL) { Task { recipe(await files.read(url)) } }
  func send(_ event: CompanionTypes.Event) {
    switch event {
    case .pulse, .connection(.refresh): break
    case .connection(.code(let result)): Diagnostics.shared.record("qr", ["result": Int(result)])
    case .connection(.sample):
      if !hasFix {
        hasFix = true
        Diagnostics.shared.record("locationFix")
      }
    default: Diagnostics.shared.record(event.diagnosticName)
    }
    do { try consume(core.update(event)) } catch {
      preconditionFailure("Crux update failed: \(error)")
    }
  }
  private func resolve(_ id: UInt32, _ output: () throws -> [UInt8]) {
    do { try consume(core.resolve(id, output())) } catch {
      preconditionFailure("Crux response failed: \(error)")
    }
  }
  private func consume(_ requests: [Request]) throws {
    if requests.contains(where: { if case .render = $0.effect { true } else { false } }) {
      let prior = view.connection
      view = try core.view()
      let next = view.connection
      if next.paired {
        TransferStatus.shared.render(next.delivery)
      } else {
        PCImport.shared.render(next.delivery)
      }
      if !next.paired && !switching {
        if next.issue != nil && prior.issue != next.issue {
          Diagnostics.shared.record("pc.failed")
        } else if next.status != prior.status {
          switch next.status {
          case "Registered": Diagnostics.shared.record("pc.registered")
          case "Connecting": Diagnostics.shared.record("pc.connecting")
          case "Choosing photos": Diagnostics.shared.record("pc.browsing")
          case "Import complete": Diagnostics.shared.record("pc.complete")
          case "Transfer failed": Diagnostics.shared.record("pc.failed")
          default: break
          }
        }
      }
      reportScreen()
      if view.ticking && clock == nil {
        clock = Task { [weak self] in
          while self?.view.ticking == true {
            do { try await Task.sleep(for: .milliseconds(500)) } catch { return }
            self?.send(.pulse)
          }
        }
      } else if !view.ticking {
        clock?.cancel()
        clock = nil
      }
    }
    for request in requests {
      if case .render = request.effect {
      } else {
        Diagnostics.shared.record(request.effect.diagnosticName)
      }
      switch request.effect {
      case .render: break
      case .authorize:
        Task {
          let access = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
          Diagnostics.shared.record("photosAdd", ["permission": access.rawValue])
          resolve(request.id) {
            try Grant(allowed: access == .authorized || access == .limited).bincodeSerialize()
          }
        }
      case .asset(let task):
        assets.perform(task) { [weak self] result in
          self?.resolve(request.id) { try result.bincodeSerialize() }
        }
      case .file(let file):
        Task {
          switch file {
          case .loadRecipes: recipe(await files.load())
          case .saveRecipes(let id, let content): recipe(await files.save(id, content: content))
          }
        }
      case .device(let device): execute(device)
      case .write(let target):
        #if DEBUG
          precondition(studio)
          let answer = outcome
          Task {
            try? await Task.sleep(for: .milliseconds(650))
            if answer == .confirmed { simulatedCurrent[target.camera] = target.setting }
            resolve(request.id) { try answer.bincodeSerialize() }
          }
        #else
          resolve(request.id) { try Outcome.rejected.bincodeSerialize() }
        #endif
      case .read(let target):
        #if DEBUG
          precondition(studio)
          resolve(request.id) {
            try Current(setting: simulatedCurrent[target.camera]).bincodeSerialize()
          }
        #else
          preconditionFailure("No camera settings adapter")
        #endif
      }
    }
  }
  func reportScreen() {
    let c = view.connection
    let phases = [
      "Stopping", "Waiting for Photos access", "Idle", "Listening", "Registering", "Registered",
      "Connecting", "Choosing photos", "Importing", "Import complete", "Transfer failed",
      "Starting",
    ]
    func bit(_ b: Bool) -> Int { b ? 1 : 0 }
    var values = [String: Int]()
    values[view.tab.diagnosticName] = 1
    if let route = view.settingsPath.last { values[route.diagnosticName] = 1 }
    values[c.action.diagnosticName] = 1
    values["phase"] = phases.firstIndex(of: c.status) ?? -1
    values["progress"] = c.progress.isFinite ? Int(min(1, max(0, c.progress)) * 100) : 0
    values["pairing"] = bit(c.pairing)
    values["paired"] = bit(c.paired)
    values["pcAutoSave"] = bit(!c.paired)
    values["code"] = bit(c.code)
    values["enabled"] = bit(c.enabled)
    values["tracking"] = bit(c.tracking)
    values["issue"] = bit(c.issue != nil || view.issue != nil)
    if let phase = phases.indices.first(where: { phases[$0] == c.status }) {
      values[
        [
          "stopping", "photosPermission", "idle", "listening", "registering", "registered",
          "connecting", "choosingPhotos", "importing", "complete", "failed", "starting",
        ][phase]] = 1
    }
    let issues = [
      "Allow access to add photos in Settings.": "photosDenied",
      "Check the hotspot password.": "passwordInvalid",
      "Check the hotspot name and password.": "hotspotInvalid",
      "Background time expired": "backgroundExpired", "Location access denied": "locationDenied",
      "Camera is busy.": "cameraBusy",
    ]
    if let message = c.issue { values[issues[message] ?? "otherError"] = 1 }
    values["historyVisible"] = bit(view.history != nil)
    values["photoDetail"] = bit(view.inspector.key != nil)
    values["history"] = c.history.count
    values["recovery"] = c.recovery.count
    values["gallery"] = c.gallery.count
    values["selected"] = Int(c.selected)
    values["choosing"] = bit(c.choose)
    values["worker"] = bit(worker != nil)
    values["ticking"] = bit(view.ticking)
    values["settingsDepth"] = view.settingsPath.count
    Diagnostics.shared.record("screen", values)
  }
  private func rememberReceiver(_ enabled: Bool) {
    do { try PairingAnchor().save(.init(guid: guid, receive: enabled)) }
    catch { Diagnostics.shared.record("pairingError", ["code": (error as NSError).code]) }
  }
  private func execute(_ device: Device) {
    switch device {
    case .receive(let request):
      requestLocalNetworkAccess()
      if request.paired { TransferStatus.shared.enable() }
      do {
        let key = request.paired ? try pairing.key() : nil
        let receiver = Worker(core: core) { [weak self] input in
          DispatchQueue.main.async {
            guard let self else { return }
            if case .ended = input {
              self.worker = nil
              if request.paired { TransferStatus.shared.stop() }
            }
            self.connect(input)
            if case .ended = input, self.switching { self.finishSwitch() }
          }
        }
        worker = receiver
        let camera = request.camera
        let address = request.address
        if !request.paired { PCImport.shared.begin(register: camera == nil) }
        DispatchQueue.global(qos: .utility).async { [guid] in
          receiver.run(camera: camera, guid: guid, key: key, address: address)
        }
        #if DEBUG
          if defaults.bool(forKey: "BrowseNext") { connect(.browse(.choose(enabled: true))) }
        #endif
      } catch {
        if request.paired { TransferStatus.shared.stop() }
        Diagnostics.shared.record("receiveError", ["code": (error as NSError).code])
        connect(.failure(error.localizedDescription))
        connect(.ended)
      }
    case .beginTransfer(let id): runtime.begin(id) { [weak self] in self?.connect(.expired($0)) }
    case .endTransfer(let id): runtime.end(id)
    case .stop: TransferStatus.shared.stop(); if let worker { fm_receiver_stop(worker.token) }
    case .gallery(let action):
      guard let worker, let bytes = try? action.bincodeSerialize(),
        fm_gallery_action(worker.token, bytes, bytes.count)
      else {
        return connect(.failure("Camera is busy."))
      }
    case .rememberPeer(let ip):
      defaults.set(ip.isEmpty ? nil : ip, forKey: "LastPeer")
    case .remember(let name): defaults.set(name, forKey: "camera")
    case .resume(let enabled):
      if switching { return }
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") { return }
      #endif
      defaults.set(enabled, forKey: view.connection.paired ? "pairedReceive" : "receive")
      if view.connection.paired { rememberReceiver(enabled) }
    case .restore(let token): restore(token)
    case .check:
      Task {
        let access = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
        Diagnostics.shared.record("photosRead", ["permission": access.rawValue])
        restore(nil)
      }
    case .code: connect(.code(entry.render(for: pairing)))
    case .saveKey:
      do {
        try entry.save(in: pairing)
        connect(.paired(try pairing.identity()))
        hasQR = true
      } catch {
        Diagnostics.shared.record("pairingError", ["code": (error as NSError).code])
        connect(.failure(error.localizedDescription))
      }
    case .clear: entry.clear()
    case .forget:
      do {
        try pairing.forget()
        rememberReceiver(false)
        hasQR = false
        connect(.forgotten)
      } catch {
        Diagnostics.shared.record("pairingError", ["code": (error as NSError).code])
        connect(.failure(error.localizedDescription))
      }
    case .requestLocation: location.request()
    case .track(let enabled):
      hasFix = false
      location.track(enabled)
    }
  }
  private func restore(_ retry: String?) {
    Task {
      let app = core
      await Task.detached(priority: .utility) {
        fm_restore_history(app.pointer, Library.folder.path, retry) { asset in
          let access = PHPhotoLibrary.authorizationStatus(for: .readWrite)
          guard let asset, access == .authorized || access == .limited else { return false }
          return PHAsset.fetchAssets(withLocalIdentifiers: [String(cString: asset)], options: nil)
            .firstObject != nil
        }
      }.value
      connect(.refresh)
    }
  }
}
