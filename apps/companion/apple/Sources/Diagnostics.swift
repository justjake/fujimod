import CompanionTypes
import Foundation
import MetricKit
import Network
import Photos
import UIKit

// Internal builds only. Payloads contain fixed labels and integers, never enum arguments.
final class Diagnostics: NSObject, MXMetricManagerSubscriber, @unchecked Sendable {
  static let shared = Diagnostics()
  private static let endpoint: (URL, String)? = {
    guard let file = Bundle.main.url(forResource: "Diagnostics", withExtension: "plist"),
      let data = try? Data(contentsOf: file),
      let fields = try? PropertyListDecoder().decode([String: String].self, from: data),
      let value = fields["endpoint"], let url = URL(string: value),
      url.scheme == "https", url.host != nil,
      let key = fields["writeKey"], !key.isEmpty else { return nil }
    return (url, key)
  }()
  static var configured: Bool { endpoint != nil }
  private struct Record: Codable {
    let id: String
    let t: Int
    let build: Int
    let source: String
    let event: String
    let fields: [String: Int]
  }
  private let queue = DispatchQueue(label: "companion.diagnostics", qos: .utility)
  private let spool: URL = {
    var folder = URL.applicationSupportDirectory.appending(
      path: "RemoteDiagnostics", directoryHint: .isDirectory)
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    var attributes = URLResourceValues()
    attributes.isExcludedFromBackup = true
    try? folder.setResourceValues(attributes)
    return folder.appending(path: "diagnostics-v1.json")
  }()
  private let monitor = NWPathMonitor()
  private var pending = [Record]()
  private var task: URLSessionDataTask?
  private var timer: DispatchWorkItem?
  private var retry = 1
  private var batchSize = 32
  private var enabled = false
  private var lastScreen = [String: Int]()
  private let sessionID = Int.random(in: 1...Int(Int32.max))
  private var generation = 0
  private var sequence = 0
  private let version = Int(Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? "") ?? 0
  private let client = URLSession(configuration: .ephemeral)
  #if targetEnvironment(simulator)
    private let origin = "sim"
  #else
    private let origin = "phone"
  #endif

  @MainActor func start() {
    guard Self.configured else { return }
    UserDefaults.standard.register(defaults: ["RemoteDiagnostics": true])
    configure(UserDefaults.standard.bool(forKey: "RemoteDiagnostics"))
    MXMetricManager.shared.add(self)
    // Prove foreground liveness without keeping the background receiver awake.
    Task { @MainActor [weak self] in
      while let self {
        try? await Task.sleep(for: .seconds(30))
        if UIApplication.shared.applicationState == .active {
          self.record(
            "foregroundHeartbeat",
            ["lowPower": ProcessInfo.processInfo.isLowPowerModeEnabled ? 1 : 0])
        }
      }
    }
    let center = NotificationCenter.default
    for (name, label) in [
      (UIApplication.didBecomeActiveNotification, "active"),
      (UIApplication.willResignActiveNotification, "inactive"),
      (UIApplication.didEnterBackgroundNotification, "background"),
      (UIApplication.willEnterForegroundNotification, "foreground"),
      (UIApplication.protectedDataWillBecomeUnavailableNotification, "dataLocked"),
      (UIApplication.protectedDataDidBecomeAvailableNotification, "dataUnlocked"),
      (UIApplication.didReceiveMemoryWarningNotification, "memoryWarning"),
      (UIApplication.willTerminateNotification, "terminating"),
      (ProcessInfo.thermalStateDidChangeNotification, "thermal"),
    ] {
      center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
        self?.record(label, ["thermal": ProcessInfo.processInfo.thermalState.rawValue])
      }
    }
    monitor.pathUpdateHandler = { [weak self] p in
      self?.record(
        "network",
        [
          "online": p.status == .satisfied ? 1 : 0,
          "cell": p.usesInterfaceType(.cellular) ? 1 : 0,
          "wifi": p.usesInterfaceType(.wifi) ? 1 : 0,
          "constrained": p.isConstrained ? 1 : 0, "expensive": p.isExpensive ? 1 : 0,
        ])
    }
    monitor.start(queue: queue)
    let os = ProcessInfo.processInfo.operatingSystemVersion
    record(
      "launch",
      [
        "major": os.majorVersion, "minor": os.minorVersion,
        "photosAdd": PHPhotoLibrary.authorizationStatus(for: .addOnly).rawValue,
        "photosRead": PHPhotoLibrary.authorizationStatus(for: .readWrite).rawValue,
      ])
  }
  func configure(_ on: Bool) {
    queue.async {
      self.generation += 1
      self.enabled = on && Self.configured
      if self.enabled {
        if let data = try? Data(contentsOf: self.spool),
          let saved = try? JSONDecoder().decode([Record].self, from: data)
        {
          self.pending = saved.filter { $0.t > Self.now - 604_800_000 }
        }
        self.record("enabled")
      } else {
        self.timer?.cancel()
        self.timer = nil
        self.task?.cancel()
        self.task = nil
        self.pending.removeAll()
        self.lastScreen.removeAll()
        try? FileManager.default.removeItem(at: self.spool)
      }
    }
  }
  private static var now: Int { Int(Date().timeIntervalSince1970 * 1000) }
  func record(_ event: String, _ fields: [String: Int] = [:]) {
    let time = Self.now
    if ConnectionEvent.phone[event] != nil || event.hasPrefix("receiver.") || event == "camera.Report" {
      let item = ConnectionEvent(id: UUID(), date: Date(timeIntervalSince1970: Double(time) / 1000),
                                 session: sessionID, event: event, fields: fields)
      DispatchQueue.main.async { ConnectionLog.shared.append(item) }
    }
    queue.async {
      guard self.enabled else { return }
      if event == "screen" {
        guard self.lastScreen != fields else { return }
        self.lastScreen = fields
      }
      var values = fields
      self.sequence += 1
      values["seq"] = self.sequence
      values["session"] = self.sessionID
      if self.pending.count >= 512 {
        self.pending.removeFirst()
        values["overflow"] = 1
      }
      self.pending.append(
        Record(
          id: UUID().uuidString, t: time, build: self.version, source: self.origin, event: event,
          fields: values))
      if self.pending.count < 64 || self.pending.count % 16 == 0 || event == "background"
        || event == "terminating" || event == "receiver.Benchmark" || event == "receiver.Replied" || event == "photosSaved"
      {
        self.persist()
      }
      self.schedule()
    }
  }
  private func persist() {
    if pending.isEmpty {
      try? FileManager.default.removeItem(at: spool)
      return
    }
    try? JSONEncoder().encode(pending).write(
      to: spool, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
  }
  private func schedule() {
    guard enabled, task == nil, timer == nil, !pending.isEmpty else { return }
    let epoch = generation
    let item = DispatchWorkItem { [weak self] in
      guard let self, self.generation == epoch else { return }
      self.flush()
    }
    timer = item
    queue.asyncAfter(deadline: .now() + (retry == 1 ? 0.35 : Double(retry)), execute: item)
  }
  private func flush() {
    timer = nil
    guard enabled, task == nil else { return }
    pending.removeAll { $0.t < Self.now - 604_800_000 }
    persist()
    let batch = Array(pending.prefix(batchSize))
    guard !batch.isEmpty else { return }
    guard let (url, key) = Self.endpoint else { return }
    var request = URLRequest(url: url)
    request.httpMethod = "POST"
    request.timeoutInterval = 8
    request.setValue("application/json", forHTTPHeaderField: "Content-Type")
    request.setValue("Bearer " + key, forHTTPHeaderField: "Authorization")
    request.httpBody = try? JSONEncoder().encode(batch)
    let ids = Set(batch.map(\.id))
    let epoch = generation
    task = client.dataTask(with: request) { [self] _, response, error in
      let status = (response as? HTTPURLResponse)?.statusCode
      queue.async { [self] in
        guard epoch == generation else { return }
        task = nil
        guard enabled else { return }
        if status == 400 && batch.count > 1 {
          batchSize = max(1, batch.count / 2)
          retry = 1
        } else if status == 204 || status == 400 {
          batchSize = 32
          pending.removeAll { ids.contains($0.id) }
          retry = 1
        } else {
          retry = min(60, retry * 2)
        }
        persist()
        schedule()
      }
    }
    task?.resume()
  }
  func didReceive(_ payloads: [MXDiagnosticPayload]) {
    for p in payloads {
      record(
        "metricKit",
        [
          "crash": p.crashDiagnostics?.count ?? 0, "hang": p.hangDiagnostics?.count ?? 0,
          "cpu": p.cpuExceptionDiagnostics?.count ?? 0,
          "disk": p.diskWriteExceptionDiagnostics?.count ?? 0,
        ])
    }
  }
  func didReceive(_ payloads: [MXMetricPayload]) {
    for p in payloads {
      record(
        "metrics",
        [
          "peakMB": Int(p.memoryMetrics?.peakMemoryUsage.converted(to: .megabytes).value ?? 0),
          "cpuSeconds": Int(p.cpuMetrics?.cumulativeCPUTime.converted(to: .seconds).value ?? 0),
        ])
    }
  }
}

extension CompanionTypes.Event {
  var diagnosticName: String {
    switch self {
    case .inspect(let x): return x.diagnosticName
    case .photo(_, let x): return x.diagnosticName
    case .pulse: return "Event.pulse"
    case .navigate: return "Event.navigate"
    case .selectCamera: return "Event.selectCamera"
    case .openLibrary: return "Event.openLibrary"
    case .back: return "Event.back"
    case .library(let x): return x.diagnosticName
    case .connection(let x): return x.diagnosticName
    case .history: return "Event.history"
    case .historyPage: return "Event.historyPage"
    case .apply: return "Event.apply"
    case .resetStudio: return "Event.resetStudio"
    case .refreshCamera: return "Event.refreshCamera"
    case .assetResult: return "Event.assetResult"
    case .completed: return "Event.completed"
    case .refreshed: return "Event.refreshed"
    case .permission: return "Event.permission"
    }
  }
}

extension CompanionTypes.Connect {
  var diagnosticName: String {
    switch self {
    case .launch: return "Connect.launch"
    case .start: return "Connect.start"
    case .stop: return "Connect.stop"
    case .register: return "Connect.register"
    case .pair: return "Connect.pair"
    case .showCode: return "Connect.showCode"
    case .savePairing: return "Connect.savePairing"
    case .cancelPairing: return "Connect.cancelPairing"
    case .forget: return "Connect.forget"
    case .code: return "Connect.code"
    case .paired: return "Connect.paired"
    case .forgotten: return "Connect.forgotten"
    case .refresh: return "Connect.refresh"
    case .ended: return "Connect.ended"
    case .failure: return "Connect.failure"
    case .locationPermission: return "Connect.locationPermission"
    case .geotag: return "Connect.geotag"
    case .sample: return "Connect.sample"
    case .browse(let x): return x.diagnosticName
    case .retry: return "Connect.retry"
    case .check: return "Connect.check"
    case .expired: return "Connect.expired"
    case .restorePeer: return "Connect.restorePeer"
    case .editAddress: return "Connect.editAddress"
    case .selectStock: return "Connect.selectStock"
    }
  }
}

extension CompanionTypes.Device {
  var diagnosticName: String {
    switch self {
    case .receive: return "Device.receive"
    case .stop: return "Device.stop"
    case .restore: return "Device.restore"
    case .check: return "Device.check"
    case .rememberPeer: return "Device.rememberPeer"
    case .remember: return "Device.remember"
    case .resume: return "Device.resume"
    case .code: return "Device.code"
    case .saveKey: return "Device.saveKey"
    case .forget: return "Device.forget"
    case .clear: return "Device.clear"
    case .requestLocation: return "Device.requestLocation"
    case .track: return "Device.track"
    case .beginTransfer: return "Device.beginTransfer"
    case .endTransfer: return "Device.endTransfer"
    case .gallery: return "Device.gallery"
    }
  }
}

extension CompanionTypes.Effect {
  var diagnosticName: String {
    switch self {
    case .render: return "Effect.render"
    case .write: return "Effect.write"
    case .read: return "Effect.read"
    case .authorize: return "Effect.authorize"
    case .device(let x): return x.diagnosticName
    case .file: return "Effect.file"
    case .asset: return "Effect.asset"
    }
  }
}

extension CompanionTypes.GalleryAction {
  var diagnosticName: String {
    switch self {
    case .choose: return "GalleryAction.choose"
    case .toggle: return "GalleryAction.toggle"
    case .next: return "GalleryAction.next"
    case .previous: return "GalleryAction.previous"
    case .download: return "GalleryAction.download"
    case .done: return "GalleryAction.done"
    }
  }
}

extension CompanionTypes.PhotoInput {
  var diagnosticName: String {
    switch self {
    case .filter: return "PhotoInput.filter"
    case .select: return "PhotoInput.select"
    case .selectVisible: return "PhotoInput.selectVisible"
    case .tap: return "PhotoInput.tap"
    case .close: return "PhotoInput.close"
    case .rate: return "PhotoInput.rate"
    case .flag: return "PhotoInput.flag"
    case .reject: return "PhotoInput.reject"
    case .protect: return "PhotoInput.protect"
    case .download: return "PhotoInput.download"
    case .pause: return "PhotoInput.pause"
    }
  }
}

extension CompanionTypes.Inspect {
  var diagnosticName: String {
    switch self {
    case .open: return "Inspect.open"
    case .load: return "Inspect.load"
    case .cancel: return "Inspect.cancel"
    case .set: return "Inspect.set"
    case .remove: return "Inspect.remove"
    case .close: return "Inspect.close"
    }
  }
}

extension CompanionTypes.LibraryEvent {
  var diagnosticName: String {
    switch self {
    case .loaded: return "LibraryEvent.loaded"
    case .imported: return "LibraryEvent.imported"
    case .failure: return "LibraryEvent.failure"
    case .search: return "LibraryEvent.search"
    case .filter: return "LibraryEvent.filter"
    case .open: return "LibraryEvent.open"
    case .new: return "LibraryEvent.new"
    case .edit: return "LibraryEvent.edit"
    case .remix: return "LibraryEvent.remix"
    case .cancel: return "LibraryEvent.cancel"
    case .change: return "LibraryEvent.change"
    case .save: return "LibraryEvent.save"
    case .saved: return "LibraryEvent.saved"
    case .close: return "LibraryEvent.close"
    }
  }
}

extension CompanionTypes.Tab {
  var diagnosticName: String {
    switch self {
    case .camera: return "Tab.camera"
    case .record: return "Tab.record"
    case .review: return "Tab.review"
    case .settings: return "Tab.settings"
    }
  }
}

extension CompanionTypes.SettingsRoute {
  var diagnosticName: String {
    switch self {
    case .library: return "SettingsRoute.library"
    case .detail: return "SettingsRoute.detail"
    }
  }
}
