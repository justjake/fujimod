import CompanionTypes
import Photos
import SwiftUI

@MainActor final class Session: ObservableObject {
  @Published private(set) var view: Screen
  private let core: AppCore
  private let defaults = UserDefaults.standard
  private var guid: UUID
  private let location = LocationAdapter()
  private let runtime = TransferRuntime()
  private var worker: Worker?
  var destination: String { "FUJI-" + guid.uuidString.prefix(6) }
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
      var resume = profile == nil ? defaults.bool(forKey: "receive") : state.receive
      Diagnostics.shared.record("pairingRestore", ["paired": profile == nil ? 0 : 1,
        "restored": local == nil ? 1 : 0, "enabled": resume ? 1 : 0])
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") { resume = defaults.bool(forKey: "receive") }
      #endif
      if let address = defaults.string(forKey: "PCAddress") { connect(.restoreAddress(address)) }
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
  func connect(_ input: Connect) { send(.connection(input)) }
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
    default: break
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
      view = try core.view()
      let next = view.connection
      if let name = view.diagnosticEvent { Diagnostics.shared.record(name) }
      if let name = view.pcEvent { Diagnostics.shared.record(name) }
      for sample in next.signals {
        Diagnostics.shared.record(sample.event, sample.fields.mapValues(Int.init), at: sample.timeMs)
      }
      TransferStatus.shared.render(next.activity)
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
    var values = view.metrics.mapValues(Int.init)
    values["worker"] = worker == nil ? 0 : 1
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
      if request.paired {
        TransferStatus.shared.enable { [weak self] wifi in self?.connect(.route(wifi)) }
      }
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
          }
        }
        worker = receiver
        let camera = request.camera
        let address = request.address
        if camera != nil || !request.paired {
          Diagnostics.shared.record("pc.listen", ["registering": camera == nil ? 1 : 0])
        }
        DispatchQueue.global(qos: .utility).async { [guid] in
          receiver.run(camera: camera, guid: guid, key: key, address: address)
        }
        #if DEBUG
          if defaults.bool(forKey: "BrowseNext") { connect(.browse(.choose(enabled: true))) }
        #endif
      } catch {
        if request.paired { TransferStatus.shared.stop() }
        TransferStatus.shared.stop()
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
    case .rememberAddress(let address): defaults.set(address, forKey: "PCAddress")
    case .rememberPeer(let ip):
      defaults.set(ip.isEmpty ? nil : ip, forKey: "LastPeer")
    case .remember(let name): defaults.set(name, forKey: "camera")
    case .resume(let enabled):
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
      } catch {
        Diagnostics.shared.record("pairingError", ["code": (error as NSError).code])
        connect(.failure(error.localizedDescription))
      }
    case .clear: entry.clear()
    case .forget:
      do {
        try pairing.forget()
        rememberReceiver(false)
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
