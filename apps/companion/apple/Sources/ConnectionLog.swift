import CompanionTypes
import SwiftUI
import UserNotifications

// Keep platform persistence and the JSON share sheet independent of the generated wire format.
struct ConnectionEvent: Codable {
  let id: String
  let date: Date
  let session: Int64
  let event: String
  let fields: [String: Int64]

  init(_ signal: Signal) {
    id = signal.id
    date = Date(timeIntervalSince1970: Double(signal.timeMs) / 1000)
    session = signal.session
    event = signal.event
    fields = signal.fields
  }

  var signal: Signal {
    Signal(id: id, timeMs: Int64((date.timeIntervalSince1970 * 1000).rounded()),
           session: session, event: event, fields: fields)
  }
}

extension TimelineRow {
  var date: Date { Date(timeIntervalSince1970: Double(signal.timeMs) / 1000) }
  var fields: [String: Int64] { signal.fields }
}

// Isolate the history view so a progress tick never serializes the entire journal.
@MainActor final class ConnectionLog: ObservableObject {
  static let shared = ConnectionLog()
  private let core = AppCore()
  @Published private(set) var screen: TimelineScreen
  var history: [TimelineRow] { screen.rows }
  func row(_ index: UInt32?) -> TimelineRow? { index.map { history[Int($0)] } }
  private let alertKey = "TransferPairingFailure"
  var pairingFailure: PairingFailure? { screen.alert.flatMap(PairingFailure.init(rawValue:)) }
  private var scheduled = false
  private var pendingSave: DispatchWorkItem?
  private let disk = DispatchQueue(label: "companion.history", qos: .utility)
  private let file = URL.applicationSupportDirectory.appending(path: "ConnectionHistory.json")
  init() {
    let data = try? Data(contentsOf: file)
    let saved = data.flatMap { try? JSONDecoder().decode([ConnectionEvent].self, from: $0) } ?? []
    _ = try! core.update(.timeline(.restore(rows: saved.map(\.signal),
      saved: UserDefaults.standard.string(forKey: alertKey), nowMs: Int64(Date().timeIntervalSince1970 * 1000))))
    screen = try! core.view().timeline!
  }

  private func updatePairing(from previous: PairingFailure?) {
    guard previous != pairingFailure else { return }
    let first = previous == nil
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

  func append(_ item: Signal) {
    // Coalesce all receiver callbacks in the current main-queue turn into one render.
    guard !(try! core.update(.timeline(.record(item)))).isEmpty, !scheduled else { return }
    scheduled = true
    DispatchQueue.main.async { self.refresh() }
  }

  private func refresh() {
    scheduled = false
    let previous = pairingFailure
    let prior = history.first?.signal.id
    screen = try! core.view().timeline!
    updatePairing(from: previous)
    persist(immediate: history.prefix { $0.signal.id != prior }.contains { $0.immediate })
  }

  func clear() {
    _ = try! core.update(.timeline(.clear))
    screen = try! core.view().timeline!
    persist(immediate: true)
  }

  private func persist(immediate: Bool) {
    pendingSave?.cancel()
    let write = DispatchWorkItem { [history, file] in
      if history.isEmpty { try? FileManager.default.removeItem(at: file); return }
      try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
      try? JSONEncoder().encode(history.map { ConnectionEvent($0.signal) }).write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
      var url = file
      var attributes = URLResourceValues()
      attributes.isExcludedFromBackup = true
      try? url.setResourceValues(attributes)
    }
    pendingSave = immediate ? nil : write
    disk.asyncAfter(deadline: .now() + (immediate ? 0 : 0.2), execute: write)
  }
}
