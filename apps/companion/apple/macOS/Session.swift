import CompanionTypes
import Photos
import SwiftUI

@MainActor final class Session: ObservableObject {
  @Published private(set) var view: Screen
  private let core: AppCore
  private let defaults = UserDefaults.standard
  private let guid: UUID
  private let location = LocationAdapter()
  private let runtime = TransferRuntime()
  private var worker: Worker?
  private var pairing: TransferPairing
  let entry = PairingEntry()
  let assets = PhotoAdapter()
  private let files: RecipeFiles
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

  private func savedPreference(_ key: String) -> Bool? {
    defaults.object(forKey: key).map { _ in defaults.bool(forKey: key) }
  }

  func start() {
    guard !started else { return }
    started = true
    #if DEBUG
      if studio { return }
    #endif
    defaults.set(guid.uuidString, forKey: "guid")
    do {
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") {
          pairing = TransferPairing(account: "test-" + guid.uuidString)
          try pairing.prepareTestPeer(in: URL.cachesDirectory.appending(path: "Peer"))
        }
      #endif
      let profile = try pairing.exists() ? pairing.identity() : nil
      var resume = savedPreference(profile == nil ? "receive" : "pairedReceive")
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") { resume = savedPreference("receive") }
      #endif
      if let names = defaults.stringArray(forKey: "registeredCameras") {
        connect(.restoreCameras(names))
      }
      if let address = defaults.string(forKey: "PCAddress") { connect(.restoreAddress(address)) }
      if let peer = defaults.string(forKey: "authenticatedPeer") {
        connect(.restorePeer(peer))
      }
      connect(
        .launch(
          Launch(
            camera: defaults.string(forKey: "camera"), paired: profile,
            resume: resume)))
    } catch { connect(.failure(error.localizedDescription)) }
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
  func connect(_ input: Connect) { send(.connection(input)) }
  func importRecipe(_ url: URL) { Task { recipe(await files.read(url)) } }
  func send(_ event: CompanionTypes.Event) {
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
      switch request.effect {
      case .render: break
      case .authorize:
        Task {
          let access = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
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
  private func execute(_ device: Device) {
    switch device {
    case .receive(let request):
      requestLocalNetworkAccess()
      do {
        let key = request.paired ? try pairing.key() : nil
        let receiver = Worker(core: core) { [weak self] input in
          DispatchQueue.main.async {
            guard let self else { return }
            if case .ended = input { self.worker = nil }
            self.connect(input)
          }
        }
        worker = receiver
        let camera = request.camera
        let address = request.address
        DispatchQueue.global(qos: .utility).async { [guid] in
          let destination = "FUJI-" + String(guid.uuidString.prefix(6))
          receiver.run(destination: destination, camera: camera, guid: guid, key: key, address: address)
        }
      } catch {
        connect(.failure(error.localizedDescription))
        connect(.ended)
      }
    case .beginTransfer(let id): runtime.begin(id) { [weak self] in self?.connect(.expired($0)) }
    case .endTransfer(let id): runtime.end(id)
    case .stop: if let worker { fm_receiver_stop(worker.token) }
    case .gallery(let action):
      guard let worker, let bytes = try? action.bincodeSerialize(),
        fm_gallery_action(worker.token, bytes, bytes.count)
      else {
        return connect(.failure("Camera is busy."))
      }
    case .remember(let names):
      defaults.set(names, forKey: "registeredCameras")
      defaults.removeObject(forKey: "camera")
    case .rememberAddress(let address): defaults.set(address, forKey: "PCAddress")
    case .rememberPeer(let peer):
      if peer.isEmpty {
        defaults.removeObject(forKey: "authenticatedPeer")
      } else {
        defaults.set(peer, forKey: "authenticatedPeer")
      }
    case .resume(let enabled):
      #if DEBUG && targetEnvironment(simulator)
        if defaults.bool(forKey: "LiveTestPeer") { return }
      #endif
      defaults.set(enabled, forKey: view.connection.paired ? "pairedReceive" : "receive")
    case .restore(let token): restore(token)
    case .check:
      Task {
        _ = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
        restore(nil)
      }
    case .code: connect(.code(entry.render(for: pairing, reuse: view.connection.paired)))
    case .saveKey:
      do {
        try entry.save(in: pairing)
        connect(.paired(try pairing.identity()))
      } catch { connect(.failure(error.localizedDescription)) }
    case .clear: entry.clear()
    case .forget:
      do {
        try pairing.forget()
        connect(.forgotten)
      } catch { connect(.failure(error.localizedDescription)) }
    case .requestLocation: location.request()
    case .track(let request): location.track(request)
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
