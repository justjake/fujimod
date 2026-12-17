import SwiftUI
import UserNotifications

// Keep the callback ABI scalar. Only fixed labels and bounded counters leave the receiver.
private let stages = [
  "Unknown", "Accepted", "ConfigureSocket", "ReadNonce", "GenerateNonce", "SendProof",
  "ReadOffer", "VerifyOffer", "ValidateMetadata", "Authenticated", "OpenInbox", "Resume",
  "SendWant", "ReadTransfer", "FirstChunk", "LastChunk", "WriteChunk", "FinalizeFile",
  "Photos", "Published", "RecordReceipt", "Recorded", "Duplicate", "SendStored",
  "SendReceipt", "Replied", "Bind", "Poll", "Accept", "ConfigureTransfer", "Advisory", "Benchmark"
]
private let steps = [
  "Connection", "TCP connection accepted", "Set socket timeouts", "Read camera challenge",
  "Generate phone challenge", "Send phone proof", "Read transfer request", "Verify camera signature",
  "Check photo metadata", "Camera authenticated", "Open inbox", "Prepare local file",
  "Request photo", "Receive image data", "First image bytes", "Last image bytes", "Write image data",
  "Finish local file", "Save to Photos", "Published to Photos", "Record import", "Import recorded",
  "Already imported", "Acknowledge duplicate", "Send receipt", "Receipt sent", "Bind listener",
  "Wait for connection", "Accept connection", "Set transfer timeouts", "Read camera report"
]
private let reasons = [
  "", "Started", "Timed out", "Peer closed the connection", "I/O error", "Random data unavailable",
  "Invalid frame length", "Frame too large", "Invalid Protobuf", "Authentication tag mismatch",
  "Unexpected message", "Invalid photo metadata", "Too many camera reports", "Invalid queue depth",
  "Invalid chunk", "Invalid JPEG", "Stopped", "Record limit reached", "Storage error",
  "Photos save failed", "Missing transfer state", "Encoding failed", "Invalid pairing"
]
private let cameraFailures = [
  "None", "Start Wi-Fi", "Join hotspot", "Connect to phone", "Generate camera challenge",
  "Send camera challenge", "Read phone challenge", "Read phone proof", "Phone proof rejected",
  "Send photo offer", "Read phone decision", "Read SD card", "Send JPEG", "Read save receipt",
  "Send status", "Pause timed out", "Allocate buffer", "Read pairing", "Find photo on SD card",
  "Read photo metadata"
]
private func name(_ names: [String], _ number: Int) -> String {
  names.indices.contains(number) ? names[number] : "Unknown (\(number))"
}
@_cdecl("fm_delivery_diagnostic")
func deliveryDiagnostic(_ n: UInt32, _ stage: UInt32, _ detail: UInt32, _ value: UInt32) {
  let fields = ["connection": Int(n), "stage": Int(stage), "detail": Int(detail), "value": Int(value)]
  let code = Int(stage)
  let step = stages.indices.contains(code) ? stages[code] : "Unknown"
  Diagnostics.shared.record("receiver." + step, fields)
}
@_cdecl("fm_benchmark_diagnostic")
func benchmarkDiagnostic(_ n: UInt32, _ stage: UInt32, _ detail: UInt32, _ expected: UInt32,
                         _ received: UInt32, _ elapsed: UInt64) {
  let us = Int(clamping: elapsed)
  var fields = ["connection": Int(n), "stage": Int(stage), "detail": Int(detail),
                "value": Int(expected), "bytes": Int(received), "elapsedUs": us]
  if us > 0 { fields["speed"] = Int(received) * 1000 / us }
  Diagnostics.shared.record("receiver.Benchmark", fields)
}

@_cdecl("fm_camera_report")
func cameraReport(_ n: UInt32, _ depth: UInt32, _ retries: UInt32, _ failure: UInt32, _ joins: UInt32, _ attempt: UInt32) {
  DispatchQueue.main.async { TransferStatus.shared.hello() }
  Diagnostics.shared.record("camera.Report", ["connection": Int(n), "depth": Int(depth),
    "retries": Int(retries), "lastFailure": Int(failure), "joins": Int(joins), "attempt": Int(attempt)])
}

struct ConnectionEvent: Codable, Identifiable {
  let id: UUID
  let date: Date
  let session: Int
  let event: String
  let fields: [String: Int]
  var connection: Int { fields["connection"] ?? 0 }
  var isReport: Bool { event == "camera.Report" }
  var stage: Int { fields["stage"] ?? 0 }
  var cause: Int { fields["detail"] ?? 0 }
  var pcEvent: Bool { event.hasPrefix("pc.") }
  var pcContact: Bool { ["pc.registered", "pc.connecting", "pc.browsing", "pc.progress", "pc.complete"].contains(event) }
  var connectionCheck: Bool { stage == 31 && fields["value"] == 1 }
  var failure: Bool {
    cause > 1 || ["pc.failed","photosFailure","receiveError","pairingError","Connect.failure","Connect.expired"].contains(event)
  }
  var priorFailure: String { name(cameraFailures, fields["lastFailure"] ?? 0) }
  var benchmarkDone: Bool { stage == 31 && cause == 0 }
  var title: String {
    if event == "pc.listen" { return fields["registering"] == 1 ? "Waiting for registration" : "Waiting for playback import" }
    if event == "pc.progress" { return fields["bytes"] == 0 ? "Receiving photo" : "Photo received" }
    if connectionCheck { return benchmarkDone ? "Connection check passed" : failure ? "Connection check failed" : "Checking connection" }
    if benchmarkDone { return "RAM benchmark · DONE sent" }
    if stage == 31 {
      if cause == 1 { return "RAM benchmark" }
      if fields["bytes"] == fields["value"], (fields["bytes"] ?? 0) > 0 {
        return "RAM benchmark · DONE send failed"
      }
      return "RAM benchmark failed"
    }
    if isReport { return "Camera report · Unverified" }
    if cause == 9 { return "Camera authentication failed" }
    if stage == 6 && cause == 3 { return "Connection closed before transfer request" }
    if stage == 3 && cause == 3 { return "Connection closed before camera challenge" }
    if stage != 0 { return name(steps, stage) }
    return Self.phone[event] ?? event
  }
  var description: String {
    if pcEvent {
      if event == "pc.progress", let bytes = fields["bytes"], bytes > 0 {
        return "PC AUTO SAVE · "+String(format: "%.2f MB · %d KB/s", Double(bytes)/1e6, fields["speed"] ?? 0)
      }
      return "PC AUTO SAVE"
    }
    if connectionCheck { return failure ? name(reasons, cause) : "Fujimod" }
    if stage == 31 {
      let requested = fields["value"] ?? 0
      let unit = requested == 1 ? "byte" : "bytes"
      if cause == 1 { return "Started · \(requested) \(unit)" }
      let count = fields["bytes"] ?? 0
      var parts = [String]()
      if failure {
        parts.append(cause == 6 || cause == 7 ? "Invalid benchmark size" : name(reasons, cause))
      }
      parts.append(count == requested ? "\(count) \(unit)" : "\(count) of \(requested) \(unit)")
      if let us = fields["elapsedUs"], us > 0 {
        parts.append("\(us) µs")
        if let speed = fields["speed"] { parts.append("\(speed) KB/s") }
      }
      return parts.joined(separator: " · ")
    }
    if isReport {
      let depth = fields["depth"] ?? 0
      return "\(depth) queued · \(fields["retries"] ?? 0) retries · \(fields["joins"] ?? 0) Wi-Fi joins\nPrevious failure · " + priorFailure
    }
    if cause > 0 {
      var text = name(reasons, cause)
      if cause == 9 { return "The transfer request’s signature didn’t match the saved pairing." }
      if let bytes = fields["value"], bytes > 0 { text += " · \(bytes) bytes" }
      return text
    }
    if event == "pairingRestore" {
      if fields["paired"] == 0 { return "No pairing found" }
      let label = fields["restored"] == 1 ? "Recovered from Keychain" : "Found in Keychain"
      return label + (fields["enabled"] == 1 ? " · Auto-receive on" : " · Auto-receive off")
    }
    if event == "network" {
      if fields["online"] == 0 { return "Offline" }
      return fields["cell"] == 1 ? "Cellular" : fields["wifi"] == 1 ? "Wi-Fi" : "Online"
    }
    if event == "progressSample" {
      return "\(fields["bytes"] ?? 0) bytes · \(fields["speed"] ?? 0) KB/s · \(fields["depth"] ?? 0) queued"
    }
    if stage > 0 && ![1,9,14,15,19,21,22,25].contains(stage) { return "Completed" }
    if let code = fields["code"] { return "Error \(code)" }
    if let v = fields["value"], v > 0, [9,14,15].contains(stage) { return "\(v) bytes" }
    if let v = fields["permission"] { return name(["Undetermined","Restricted","Denied","Allowed","Limited"], v) }
    if let v = fields["granted"] { return v == 1 ? "Granted" : "Unavailable" }
    if event == "thermal" { return name(["Nominal","Fair","Serious","Critical"], fields["thermal"] ?? 0) }
    if event == "queueChange" { return "\(fields["depth"] ?? 0) queued" }
    return ""
  }
  static let phone = [
    "pc.listen":"Waiting for camera", "pc.progress":"Photo transfer", "pc.registered":"Camera registered",
    "pc.connecting":"Connecting to camera", "pc.browsing":"Choosing photos",
    "pc.complete":"Import complete", "pc.failed":"Connection or import failed",
    "pairingRestore":"Saved pairing", "launch":"App launched", "active":"App active", "background":"App in background",
    "inactive":"App inactive", "foreground":"App in foreground", "network":"Phone network",
    "backgroundTask":"Background time", "Connect.expired":"Background time expired",
    "workerStart":"Receiver starting", "workerEnd":"Receiver stopped", "photosBegin":"Saving to Photos",
    "photosSaved":"Saved to Photos", "photosFailure":"Photos save failed", "photosAdd":"Photos access",
    "receiveError":"Receiver failed", "pairingError":"Pairing failed", "Connect.failure":"Connection failed",
    "Connect.paired":"Pairing saved", "Connect.forgotten":"Pairing removed", "Connect.stop":"Stop requested",
    "Connect.resume":"Resume requested", "Connect.pair":"Pairing started", "Connect.showCode":"QR code requested",
    "thermal":"Thermal state", "memoryWarning":"Memory warning", "dataLocked":"Device locked",
    "dataUnlocked":"Device unlocked", "terminating":"App terminating", "progressSample":"Transfer progress",
    "queueChange":"Camera queue", "cameraPause":"Camera paused transfer", "cameraResume":"Camera resumed transfer"
  ]
}

@MainActor final class ConnectionLog: ObservableObject {
  static let shared = ConnectionLog()
  @Published private(set) var history: [ConnectionEvent] = []
  private var monitor = PairingMonitor()
  private let alertKey = "TransferPairingFailure"
  @Published private(set) var pairingFailure: PairingFailure?
  private var pendingSave: DispatchWorkItem?
  private let disk = DispatchQueue(label: "companion.history", qos: .utility)
  private let file = URL.applicationSupportDirectory.appending(path: "ConnectionHistory.json")
  init() {
    if let data = try? Data(contentsOf: file),
       let rows = try? JSONDecoder().decode([ConnectionEvent].self, from: data) {
      history = rows.filter { $0.date.timeIntervalSinceNow > -604800 }
    }
    if let saved = UserDefaults.standard.string(forKey: alertKey) {
      monitor = PairingMonitor(failure: PairingFailure(rawValue: saved))
    } else {
      for row in history.reversed() { monitor.observe(row) }
    }
    pairingFailure = monitor.failure
  }

  private func updatePairing(_ item: ConnectionEvent) {
    monitor.observe(item)
    guard monitor.failure != pairingFailure else { return }
    let first = pairingFailure == nil
    pairingFailure = monitor.failure
    UserDefaults.standard.set(pairingFailure?.rawValue ?? "", forKey: alertKey)
    let center = UNUserNotificationCenter.current()
    let id = "transfer-pairing"
    if let pairingFailure {
      guard first else { return }
      let notice = UNMutableNotificationContent()
      notice.title = TransferStatus.shared.camera + " · Pairing Failed"
      notice.body = pairingFailure.message + " Pair again with a QR code."
      center.add(UNNotificationRequest(identifier: id, content: notice, trigger: nil))
    } else {
      center.removePendingNotificationRequests(withIdentifiers: [id])
      center.removeDeliveredNotifications(withIdentifiers: [id])
    }
  }

  func append(_ item: ConnectionEvent) {
    if item.event == "pc.progress", let bytes = item.fields["bytes"], bytes > 0,
       bytes != item.fields["expected"] { return }
    updatePairing(item)
    history.insert(item, at: 0)
    if history.count > 512 { history.removeLast(history.count - 512) }
    persist(immediate: item.failure || item.stage == 25 || item.benchmarkDone || item.event == "background")
  }
  func clear() { history.removeAll(); persist(immediate: true) }
  private func persist(immediate: Bool) {
    pendingSave?.cancel()
    let write = DispatchWorkItem { [history, file] in
      if history.isEmpty { try? FileManager.default.removeItem(at: file); return }
      try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
      try? JSONEncoder().encode(history).write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
      var url = file
      var attributes = URLResourceValues()
      attributes.isExcludedFromBackup = true
      try? url.setResourceValues(attributes)
    }
    pendingSave = immediate ? nil : write
    disk.asyncAfter(deadline: .now() + (immediate ? 0 : 0.2), execute: write)
  }
}
