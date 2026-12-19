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
  private func updateDestination(hotspot: String) {
    let fallback = "iPhone-" + String(guid.uuidString.prefix(6))
    connect(.destinationDefaults(fallback: fallback, hotspot: hotspot))
  }
  private var primaryPairing: TransferPairing
  private var directoryKey = "CameraDirectory"

  private func keyStore(for id: String, primary: String) -> TransferPairing {
    id == primary ? primaryPairing : TransferPairing(account: primaryPairing.account + "." + id)
  }

  private var pairing: TransferPairing {
    guard let book = view.connection.book, let first = book.directory.entries.first,
          let slot = book.slots.first(where: { $0.profile == book.directory.selected }) else {
      return primaryPairing
    }
    return keyStore(for: slot.sync, primary: first.id)
  }

  static func savedBook(from defaults: UserDefaults, forKey directoryKey: String) throws -> CameraBook? {
    if let data = defaults.dictionary(forKey: directoryKey)?["book"] as? Data {
      return try CameraBook.bincodeDeserialize(input: Array(data))
    }
    // Upgrade existing installations in place without copying credentials.
    guard let data = defaults.data(forKey: directoryKey) else { return nil }
    let directory = try CameraDirectory.bincodeDeserialize(input: Array(data))
    let slots = directory.entries.map { entry in
      let key = "CameraRemote.profile." + entry.id
      let name = defaults.string(forKey: key + ".name") ?? ""
      return CameraSlot(profile: entry.id, sync: entry.id, remote: entry.id,
                        remoteName: name.isEmpty ? nil : name, contact: defaults.double(forKey: key + ".contact"))
    }
    return CameraBook(directory: directory, slots: slots)
  }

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
    primaryPairing = TransferPairing(account: "hotspot-" + guid.uuidString)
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

  private func savedPreference(_ key: String) -> Bool? {
    defaults.object(forKey: key).map { _ in defaults.bool(forKey: key) }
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
      let state = try PairingAnchor().resolve(local: local, receive: savedPreference("pairedReceive"))
      guid = state.guid
      primaryPairing = TransferPairing(account: "hotspot-" + guid.uuidString)
      defaults.set(guid.uuidString, forKey: "guid")
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") {
          primaryPairing = TransferPairing(account: "test-" + guid.uuidString)
          directoryKey = "TestDirectory." + (defaults.string(forKey: "camera") ?? "")
          try primaryPairing.prepareTestPeer(in: URL.cachesDirectory.appending(path: "Peer"))
        }
      #endif
      let profile = try primaryPairing.exists() ? primaryPairing.identity() : nil
      var book = try Self.savedBook(from: defaults, forKey: directoryKey)
      if var saved = book, let first = saved.directory.entries.first {
        for i in saved.directory.entries.indices {
          guard let slot = saved.slots.first(where: { $0.profile == saved.directory.entries[i].id }) else {
            throw CocoaError(.fileReadCorruptFile)
          }
          let store = keyStore(for: slot.sync, primary: first.id)
          saved.directory.entries[i].sync = try store.exists() ? store.identity() : nil
        }
        book = saved
      }
      let hasPairing = book?.directory.entries.contains { $0.sync != nil } ?? (profile != nil)
      var resume = hasPairing ? state.receive : savedPreference("receive")
      Diagnostics.shared.record("pairingRestore", ["paired": hasPairing ? 1 : 0,
        "restored": local == nil ? 1 : 0, "enabled": resume == false ? 0 : 1])
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") { resume = savedPreference("receive") }
      #endif
      for (id, name) in defaults.dictionary(forKey: "CameraNicknames") as? [String: String] ?? [:] {
        connect(.renameCamera(id: id, name: name))
      }
      if let book {
        connect(.restoreDirectory(book))
      } else {
        if let names = defaults.stringArray(forKey: "registeredCameras") {
          connect(.restoreCameras(names))
        }
        if let address = defaults.string(forKey: "PCAddress") { connect(.restoreAddress(address)) }
        if let peer = defaults.string(forKey: "LastPeer") { connect(.restorePeer(peer)) }
      }
      updateDestination(hotspot: PersonalHotspot().load()?.name ?? "")
      if let name = defaults.string(forKey: "PCDestination") {
        connect(.editDestination(name))
      }
      connect(.confirmImports(!defaults.bool(forKey: "PCImportAutomatically")))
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
      if defaults.bool(forKey: "Geotag") { connect(.geotag(.record)) }
    #endif
  }
  func recipe(_ input: LibraryEvent) { send(.library(input)) }
  func renameCamera(_ id: String, to name: String) {
    let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
    var names = defaults.dictionary(forKey: "CameraNicknames") as? [String: String] ?? [:]
    names[id] = name.isEmpty ? nil : name
    defaults.set(names, forKey: "CameraNicknames")
    connect(.renameCamera(id: id, name: name))
  }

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
      let prior = view.connection
      view = try core.view()
      let next = view.connection
      if next.customDestination != prior.customDestination {
        defaults.set(next.customDestination, forKey: "PCDestination")
      }
      if let book = next.book, book != prior.book {
        defaults.set(["book": Data(try book.bincodeSerialize())], forKey: directoryKey)
      }
      if let name = view.diagnosticEvent { Diagnostics.shared.record(name) }
      if let name = view.pcEvent { Diagnostics.shared.record(name) }
      for sample in next.signals {
        Diagnostics.shared.record(sample.event, sample.fields.mapValues(Int.init), at: sample.timeMs)
      }
      TransferStatus.shared.render(next)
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
      TransferStatus.shared.enable { [weak self] wifi in self?.connect(.route(wifi)) }
      do {
        let key = request.paired ? try pairing.key() : nil
        let receiver = Worker(core: core) { [weak self] input in
          DispatchQueue.main.async {
            guard let self else { return }
            if case .ended = input {
              self.worker = nil
              TransferStatus.shared.stop()
            }
            self.connect(input)
          }
        }
        worker = receiver
        let destination = view.connection.destination
        let camera = request.camera
        let address = request.address
        Diagnostics.shared.record("pc.listen", ["cameras": view.connection.cameras.count])
        DispatchQueue.global(qos: .utility).async { [guid] in
          receiver.run(destination: destination, camera: camera, guid: guid, key: key, address: address)
        }
      } catch {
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
    case .remember(let names):
      defaults.set(names, forKey: "registeredCameras")
      defaults.removeObject(forKey: "camera")
    case .resume(let enabled):
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") { return }
      #endif
      defaults.set(enabled, forKey: "receive")
      if view.connection.cameras.contains(where: { $0.sync != nil }) {
        defaults.set(enabled, forKey: "pairedReceive")
        rememberReceiver(enabled)
      }
    case .restore(let token): restore(token)
    case .check:
      Task {
        let access = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
        Diagnostics.shared.record("photosRead", ["permission": access.rawValue])
        restore(nil)
      }
    case .code:
      let result = entry.render(for: pairing, reuse: view.connection.paired)
      if result == 0 { updateDestination(hotspot: entry.name) }
      connect(.code(result))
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
    case .track(let request):
      hasFix = false
      location.track(request)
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
