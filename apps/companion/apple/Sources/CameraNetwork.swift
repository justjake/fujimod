#if os(iOS)
import CompanionTypes
import Network
import SwiftUI

enum NetworkSettings: String, CaseIterable {
  case hotspot, wifi, enable, restart, recovery

  var name: String { ShortcutFile.name }

  var buttonTitle: String {
    switch self {
    case .hotspot: "Open Personal Hotspot Settings"
    case .wifi: "Open Wi-Fi Settings"
    case .enable: "Enable Personal Hotspot"
    case .restart: "Restart Personal Hotspot"
    case .recovery: "Open Hotspot and Return"
    }
  }

  var settingsPane: String { self == .wifi ? "Wi-Fi" : "Personal Hotspot" }

  func runURL(id: UUID) -> URL {
    URL(string: "shortcuts://x-callback-url/run-shortcut")!.appending(queryItems: [
      URLQueryItem(name: "name", value: name),
      URLQueryItem(name: "input", value: "text"),
      URLQueryItem(name: "text", value: rawValue),
      URLQueryItem(name: "x-error", value: "fujimod://shortcut-error/\(id.uuidString)"),
    ])
  }
}

enum ShortcutFile {
  static let name = "Fujimod iPhone"

  static func importURL() throws -> URL {
    guard let signed = Bundle.main.url(forResource: "iPhone.generated", withExtension: "shortcut") else {
      throw CocoaError(.fileNoSuchFile)
    }
    // Shortcuts uses the imported filename when naming the shortcut.
    let file = FileManager.default.temporaryDirectory.appendingPathComponent(name + ".shortcut")
    try Data(contentsOf: signed).write(to: file, options: .atomic)
    return file
  }
}

@MainActor @Observable final class SettingsShortcuts {
  struct Prompt: Equatable {
    enum Kind { case setup, failed, unavailable }
    let pane: NetworkSettings
    let kind: Kind
    var title: String { kind == .unavailable ? "Can’t Open Shortcuts" : ShortcutFile.name }
  }

  var prompt: Prompt?
  private let defaults: UserDefaults
  private let open: (URL) async -> Bool
  private static let runKey = ShortcutFile.name + ".run"
  private static let commandKey = ShortcutFile.name + ".command"

  init(defaults: UserDefaults = .standard, open: @escaping (URL) async -> Bool = { await UIApplication.shared.open($0) }) {
    self.defaults = defaults
    self.open = open
  }

  private var lastRun: UUID? {
    defaults.string(forKey: Self.runKey).flatMap(UUID.init(uuidString:))
  }

  private func clearRun() {
    defaults.removeObject(forKey: Self.runKey)
    defaults.removeObject(forKey: Self.commandKey)
  }

  func request(_ pane: NetworkSettings) async {
    if lastRun != nil {
      await run(pane)
    } else {
      prompt = Prompt(pane: pane, kind: .setup)
    }
  }

  func add(_ pane: NetworkSettings) async {
    // An import sheet can be canceled. Only a run attempts to establish installation.
    clearRun()
    prompt = nil
    guard let file = try? ShortcutFile.importURL(), await open(file) else {
      prompt = Prompt(pane: pane, kind: .unavailable)
      return
    }
  }

  func run(_ pane: NetworkSettings) async {
    // Persist the latest command before handoff, including across relaunches.
    let id = UUID()
    prompt = nil
    defaults.set(id.uuidString, forKey: Self.runKey)
    defaults.set(pane.rawValue, forKey: Self.commandKey)
    if await !open(pane.runURL(id: id)), lastRun == id {
      clearRun()
      prompt = Prompt(pane: pane, kind: .unavailable)
    }
  }

  func handleError(_ url: URL) {
    guard url.scheme == "fujimod", url.host == "shortcut-error", url.pathComponents.count == 2,
          let id = UUID(uuidString: url.lastPathComponent), id == lastRun,
          let command = defaults.string(forKey: Self.commandKey),
          let pane = NetworkSettings(rawValue: command) else { return }
    clearRun()
    prompt = Prompt(pane: pane, kind: .failed)
  }
}

struct PhoneWiFi: Equatable {
  var address: String?
  var connected = false
  var hosting = false
  var netmask: UInt32?

  var cameraCandidate: Bool {
    guard connected, !hosting, let address, let ip = IPv4Address(address) else { return false }
    #if DEBUG && targetEnvironment(simulator)
    if address == "127.0.0.1" && UserDefaults.standard.bool(forKey: "CameraRemotePeer") { return true }
    #endif
    let bytes = ip.rawValue
    guard bytes.prefix(2).elementsEqual([192, 168]) else { return false }
    // Stock X70 chooses the third octet from its millisecond clock.
    // Only consider that lease when 192.168.0.1 is on this Wi-Fi subnet.
    if netmask == 0xffff0000 && bytes[3] == 2 { return true }
    return bytes[2] == 0 && (2...254).contains(bytes[3]) && netmask == 0xffffff00
  }

  func label(verified: Bool) -> String {
    if hosting { return "Personal Hotspot" }
    if !connected { return "Not Connected" }
    return verified ? "Camera Hotspot" : "Wi-Fi Network"
  }

  // Look at the local Wi-Fi interface even when cellular is the internet route.
  // Hosting may appear on a separate bridge without a default-route change.
  static func read(path: NWPath) -> Self {
    let wifi = Set(path.availableInterfaces.filter { $0.type == .wifi }.map(\.name))
    var state = Self(connected: path.status == .satisfied && path.usesInterfaceType(.wifi))
    var list: UnsafeMutablePointer<ifaddrs>?
    guard getifaddrs(&list) == 0, let first = list else { return state }
    defer { freeifaddrs(first) }
    for item in sequence(first: first, next: { $0.pointee.ifa_next }) {
      let interface = item.pointee
      let required = UInt32(IFF_UP | IFF_RUNNING | IFF_BROADCAST)
      guard interface.ifa_flags & required == required,
        let address = interface.ifa_addr, address.pointee.sa_family == AF_INET
      else { continue }
      let ip = address.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee.sin_addr }
      let text = withUnsafeBytes(of: ip) { $0.map(String.init).joined(separator: ".") }
      // The usual iPhone tethering gateway and /28 prefix are a hint, not an SSID.
      let mask = interface.ifa_netmask?.withMemoryRebound(to: sockaddr_in.self, capacity: 1) {
        $0.pointee.sin_addr.s_addr.bigEndian
      }
      if text == "172.20.10.1", mask == 0xfffffff0 {
        return Self(address: text, connected: true, hosting: true)
      }
      if wifi.contains(String(cString: interface.ifa_name)) {
        state = Self(address: text, connected: true, netmask: mask)
      }
    }
    return state
  }
}

@MainActor final class CameraNetwork: ObservableObject {
  @Published private(set) var wifi: PhoneWiFi?
  @Published private(set) var detected: String?
  private(set) var detectedAt: Date?
  var verified: Bool { detected != nil }
  var verifiedAddress: UInt32? {
    guard verified, let address = wifi?.address, let ip = IPv4Address(address) else { return nil }
    return ip.rawValue.reduce(UInt32(0)) { ($0 << 8) | UInt32($1) }
  }
  private var retryAfter: ContinuousClock.Instant?
  private var forgotten = false
  private let probe: (UInt32) async -> (Bool, String)
  @Published private(set) var checking = false
  @Published private(set) var issue: String?
  private var monitor: NWPathMonitor?
  private var revision = 0

  init(probe: @escaping (UInt32) async -> (Bool, String) = CameraNetwork.remoteCheck) {
    self.probe = probe
  }

  func start() {
    guard monitor == nil else { return }
    #if DEBUG && targetEnvironment(simulator)
    if UserDefaults.standard.bool(forKey: "CameraRemotePeer") {
      update(PhoneWiFi(address: "127.0.0.1", connected: true))
      return
    }
    #endif
    let route = NWPathMonitor(requiredInterfaceType: .wifi)
    monitor = route
    route.pathUpdateHandler = { [weak self, weak route] path in
      Task { @MainActor in
        guard let self, let route, self.monitor === route else { return }
        self.update(PhoneWiFi.read(path: path))
      }
    }
    route.start(queue: .main)
  }

  func refresh() {
    if let monitor { update(PhoneWiFi.read(path: monitor.currentPath)) }
  }

  func stop() {
    monitor?.cancel()
    monitor = nil
    reset()
    wifi = nil
  }

  func update(_ new: PhoneWiFi) {
    if new != wifi {
      forgotten = false
      retryAfter = nil
      reset()
      wifi = new
    }
  }

  func reset() {
    revision += 1
    detected = nil
    detectedAt = nil
    issue = nil
  }

  func forget() {
    reset()
    forgotten = true
  }

  // A Wi-Fi address is only a candidate. Require the Camera Remote greeting
  // before labeling the network, and leave saved camera identities alone.
  func discover(available: Bool, now: ContinuousClock.Instant = .now) async {
    guard available, !checking, !verified, !forgotten, !Task.isCancelled,
          retryAfter.map({ now >= $0 }) ?? true,
          wifi?.cameraCandidate == true else { return }
    _ = await check(automatic: true, now: now)
  }

  func check(automatic: Bool = false, now: ContinuousClock.Instant = .now) async -> String? {
    guard !checking else { return nil }
    if !automatic {
      reset()
      forgotten = false
    }
    guard let wifi, wifi.connected, !wifi.hosting, let address = wifi.address,
          let ip = IPv4Address(address) else {
      if !automatic { issue = "No camera Wi-Fi connection." }
      return nil
    }
    let attempt = revision
    retryAfter = now.advanced(by: .seconds(60))
    checking = true
    defer { checking = false }
    let local = ip.rawValue.reduce(UInt32(0)) { ($0 << 8) | UInt32($1) }
    let (ok, message) = await probe(local)
    guard attempt == revision, !Task.isCancelled else { return nil }
    guard ok else {
      if !automatic { issue = message }
      return nil
    }
    issue = nil
    detectedAt = .now
    detected = message
    return message
  }

  private nonisolated static func remoteCheck(_ local: UInt32) async -> (Bool, String) {
    await Task.detached {
      var reply = FMBytes()
      let success = fm_check_remote(local, &reply)
      defer { fm_release(reply) }
      let bytes = UnsafeBufferPointer(start: reply.data, count: reply.length)
      return (success, String(decoding: bytes, as: UTF8.self))
    }.value
  }
}

struct WiFiSection: View {
  @Environment(SettingsShortcuts.self) private var shortcuts
  @ObservedObject var network: CameraNetwork
  var body: some View {
    Section {
      LabeledContent("Type", value: network.wifi?.label(verified: network.verified) ?? "Checking…")
      LabeledContent("IP Address") {
        Text(network.wifi?.address ?? "—").monospacedDigit().textSelection(.enabled)
      }
      settingsButton(.hotspot)
      settingsButton(.recovery)
      settingsButton(.wifi)
    } header: {
      Text("Wi-Fi").font(.headline).foregroundStyle(.primary).textCase(nil)
    }
  }

  private func settingsButton(_ pane: NetworkSettings) -> some View {
    Button(pane.buttonTitle) { Task { await shortcuts.request(pane) } }
      .contextMenu {
        if pane == .hotspot {
          ForEach([NetworkSettings.enable, .restart], id: \.self) { command in
            Button(command.buttonTitle) { Task { await shortcuts.request(command) } }
          }
        }
        Button("Add Shortcut") { Task { await shortcuts.add(pane) } }
      }
  }
}

struct CameraRemoteSection: View {
  @EnvironmentObject private var session: Session
  @ObservedObject var network: CameraNetwork
  let slot: CameraSlot?

  var body: some View {
    Section {
      Button {
        Task {
          if let slot, let camera = await network.check() {
            session.connect(.remoteContact(id: slot.profile, name: camera, contact: Date.now.timeIntervalSince1970))
          }
        }
      } label: {
        HStack {
          Text("Check Camera Connection")
          Spacer()
          if network.checking { ProgressView() }
        }
      }.disabled(network.checking)
      if let issue = network.issue { Text(issue).foregroundStyle(.orange) }
      if let current = network.detected ?? slot?.remoteName {
        LabeledContent("Camera Name", value: current)
        LabeledContent("Last Contact") {
          Text(network.detectedAt ?? Date(timeIntervalSince1970: slot?.contact ?? 0), style: .relative)
        }
      }
    } header: {
      ConnectionHeader(title: "Camera Remote / XApp", kind: .remote, name: slot?.remoteName) {
        network.forget()
        if let slot { session.connect(.forgetRemote(slot.profile)) }
      }.disabled(network.checking)
    } footer: {
      Text("Start Wireless Communication on the camera, then join its Wi-Fi network in Settings.")
    }
    .onChange(of: network.detectedAt, initial: true) {
      if let slot, let name = slot.remoteName, network.detected == name, let time = network.detectedAt {
        session.connect(.remoteContact(id: slot.profile, name: name, contact: time.timeIntervalSince1970))
      }
    }
  }
}
#endif
