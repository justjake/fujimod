#if os(iOS)
import SwiftUI
import UserNotifications

@MainActor protocol ContactAlertCenter: AnyObject {
  func authorized() async -> Bool
  func identifiers() async -> Set<String>
  func add(_ request: UNNotificationRequest) async throws
  func remove(_ identifiers: [String])
}

@MainActor private final class LocalContactAlertCenter: ContactAlertCenter {
  let center = UNUserNotificationCenter.current()
  func authorized() async -> Bool {
    switch await center.notificationSettings().authorizationStatus {
    case .authorized, .provisional, .ephemeral: return true
    default: return false
    }
  }
  func identifiers() async -> Set<String> {
    let pending = await center.pendingNotificationRequests().map(\.identifier)
    let delivered = await center.deliveredNotifications().map { $0.request.identifier }
    return Set(pending + delivered).filter { $0.hasPrefix(ContactExpectation.prefix) }
  }
  func add(_ request: UNNotificationRequest) async throws { try await center.add(request) }
  func remove(_ identifiers: [String]) {
    center.removePendingNotificationRequests(withIdentifiers: identifiers)
    center.removeDeliveredNotifications(withIdentifiers: identifiers)
  }
}

@MainActor final class ContactAlerts: NSObject, ObservableObject, UNUserNotificationCenterDelegate {
  static let shared = ContactAlerts(center: LocalContactAlertCenter(), defaults: .standard)
  @Published private(set) var expectations: [String: ContactExpectation] = [:]
  @Published private(set) var cameraRequested = false
  @Published private var dismissed: [String: String] = [:]
  private let center: ContactAlertCenter
  private let now: () -> Date
  private var installed: [String: ContactExpectation] = [:]
  private var operation: Task<Void, Never>?
  private var generation = 0
  private static let recoveryKey = "ContactRecovery.v1"
  private let defaults: UserDefaults?
  private var remembered: [String: ContactExpectation]
  private var restorable: [String: ContactExpectation]
  private var lastContacts: [String: Int64]
  private var validated = false
  private var persisted: ContactRecoverySnapshot

  init(center: ContactAlertCenter, now: @escaping () -> Date = Date.init,
       defaults: UserDefaults? = nil) {
    self.center = center
    self.now = now
    self.defaults = defaults
    let data = defaults?.data(forKey: Self.recoveryKey)
    let snapshot = data.flatMap { try? JSONDecoder().decode(ContactRecoverySnapshot.self, from: $0) }
      ?? ContactRecoverySnapshot()
    persisted = snapshot
    remembered = snapshot.expectations
    restorable = snapshot.expectations
    lastContacts = snapshot.lastContacts
    super.init()
    dismissed = snapshot.dismissed
    // Do not expose or schedule saved state until the restored pairing book confirms it.
  }

  // Install at App initialization so a notification that launches the app can
  // route to Camera after Root subscribes to cameraRequested.
  func install() { UNUserNotificationCenter.current().delegate = self }
  func consumedCameraRequest() { cameraRequested = false }

  // Call only after the pairing book has loaded. An empty startup projection is
  // not a clear; a newer authenticated contact, stop, dismissal or unpair is.
  func render(_ projections: [String: ContactExpectation],
              pairedEndpoints: [String: Set<String>], authenticatedContacts: [String: Int64]) {
    for (id, contact) in authenticatedContacts {
      lastContacts[id] = max(lastContacts[id] ?? contact, contact)
    }
    func eligible(_ value: ContactExpectation) -> Bool {
      guard pairedEndpoints[value.camera]?.contains(value.endpoint) == true else { return false }
      if let contact = lastContacts[value.camera] {
        guard let prior = value.lastContactMs, prior >= contact else { return false }
      }
      return true
    }
    restorable = restorable.filter { eligible($0.value) }
    var next = restorable
    for (id, projection) in projections where eligible(projection) {
      next[id] = projection
      restorable.removeValue(forKey: id)
    }
    update(next)
  }

  func update(_ next: [String: ContactExpectation], refresh: Bool = false) {
    let changed = !validated || expectations != next
    validated = true
    for (id, old) in remembered where next[id] == nil {
      dismissed[id] = old.contactToken
    }
    restorable = restorable.filter { next[$0.key] != nil }
    remembered = next
    if expectations != next { expectations = next }
    persist()
    if changed || refresh { reconcile(refresh: refresh) }
  }

  func refresh() {
    guard validated else { return }
    reconcile(refresh: true)
  }

  func stop() {
    restorable.removeAll()
    update([:], refresh: true)
  }

  private func persist() {
    guard let defaults else { return }
    let snapshot = ContactRecoverySnapshot(expectations: remembered, dismissed: dismissed,
      lastContacts: lastContacts)
    guard snapshot != persisted else { return }
    if let data = try? JSONEncoder().encode(snapshot) {
      defaults.set(data, forKey: Self.recoveryKey)
      persisted = snapshot
    }
  }

  func expectation(endpoint: String) -> ContactExpectation? {
    expectations.values.first { $0.endpoint == endpoint && dismissed[$0.camera] != $0.contactToken }
  }

  func prompt(endpoint: String, at date: Date) -> ContactExpectation? {
    expectations.values.first {
      $0.endpoint == endpoint && $0.overdue(at: date) && dismissed[$0.camera] != $0.contactToken
    }
  }

  func dismiss(_ expectation: ContactExpectation) {
    guard remembered[expectation.camera]?.token == expectation.token else { return }
    dismissed[expectation.camera] = expectation.contactToken
    persist()
    if validated { reconcile(refresh: false) }
  }

  func isCurrent(_ request: UNNotificationRequest) -> Bool {
    guard let camera = request.content.userInfo["camera"] as? String,
      let expectation = expectations[camera], request.identifier == expectation.identifier,
      expectation.matches(request.content.userInfo), expectation.overdue(at: now()),
      dismissed[camera] != expectation.contactToken else { return false }
    return true
  }

  private func reconcile(refresh: Bool) {
    generation += 1
    let version = generation
    let previous = operation
    // Serialize add/remove: an in-flight OS add must finish before a newer
    // authenticated contact cancels it, including stop or unpair.
    operation = Task {
      await previous?.value
      guard version == generation else { return }
      let identifiers = await center.identifiers()
      let allowed = await center.authorized()
      guard version == generation else { return }
      let desired = expectations.filter { dismissed[$0.key] != $0.value.contactToken }
      let keep = Set(desired.values.map(\.identifier))
      center.remove(Array(identifiers.subtracting(allowed ? keep : [])))
      for (id, old) in installed where refresh || !allowed || desired[id] != old {
        center.remove([old.identifier])
        installed.removeValue(forKey: id)
      }
      guard allowed else { return }
      for (id, expectation) in desired where installed[id] != expectation {
        guard version == generation else { return }
        center.remove([expectation.identifier])
        // Do not replay overdue alerts after relaunch or a permission change.
        // The in-app prompt still reflects the current core expectation.
        guard expectation.alertDate > now() else { continue }
        let notice = UNMutableNotificationContent()
        notice.title = expectation.name + " · Contact Overdue"
        notice.body = "Open Fujimod to check the camera connection."
        notice.userInfo = ["camera": id, "contact": expectation.token]
        let trigger = UNTimeIntervalNotificationTrigger(
          timeInterval: max(1, expectation.alertDate.timeIntervalSince(now())), repeats: false)
        do {
          try await center.add(UNNotificationRequest(identifier: expectation.identifier,
            content: notice, trigger: trigger))
          installed[id] = expectation
        } catch {
          // Retry on the next projection or foreground; never change permission.
        }
      }
    }
  }

  func settled() async {
    var version: Int
    repeat {
      version = generation
      await operation?.value
    } while version != generation
  }

  nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
    willPresent notification: UNNotification,
    withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
    Task { @MainActor in
      let request = notification.request
      if request.identifier.hasPrefix(ContactExpectation.prefix) {
        // A late delivery for an older deadline must not cancel the new pending
        // request, which uses the same per-camera identifier.
        completionHandler(isCurrent(request) ? [.banner, .list] : [])
      } else {
        completionHandler([.banner, .list])
      }
    }
  }

  nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
    didReceive response: UNNotificationResponse, withCompletionHandler completionHandler: @escaping () -> Void) {
    Task { @MainActor in
      if response.actionIdentifier == UNNotificationDismissActionIdentifier,
         let camera = response.notification.request.content.userInfo["camera"] as? String,
         let expectation = expectations[camera] ?? remembered[camera],
         expectation.matches(response.notification.request.content.userInfo) {
        dismiss(expectation)
      } else if response.actionIdentifier == UNNotificationDefaultActionIdentifier {
        // Even a stale tap only opens Camera. It never runs a settings shortcut.
        cameraRequested = true
      }
      completionHandler()
    }
  }
}

struct MissedContactPrompt: View {
  let endpoint: String
  @ObservedObject private var alerts = ContactAlerts.shared
  @Environment(SettingsShortcuts.self) private var shortcuts

  @State private var date = Date.now

  var body: some View {
    let expectation = alerts.expectation(endpoint: endpoint)
    Group {
      if let expectation, expectation.overdue(at: date) {
        VStack(alignment: .leading, spacing: 10) {
          Label("Camera Contact Overdue", systemImage: "exclamationmark.triangle.fill")
            .foregroundStyle(.orange)
          Text("If the camera is off, turn it on. If Sync is paused, resume it on the camera. If the hotspot is unavailable, open Personal Hotspot or try Hotspot Recovery.")
            .font(.subheadline).foregroundStyle(.secondary)
          Button("Open Personal Hotspot") { Task { await shortcuts.request(.hotspot) } }
          Button("Open Hotspot and Return") { Task { await shortcuts.request(.recovery) } }
          Button("Dismiss", role: .cancel) { alerts.dismiss(expectation) }
        }.buttonStyle(.borderless).padding(.vertical, 5)
      }
    }
    .task(id: expectation?.token) {
      date = .now
      guard let expectation else { return }
      let delay = expectation.alertDate.timeIntervalSinceNow
      if delay > 0 {
        do { try await Task.sleep(for: .seconds(delay)) } catch { return }
        guard !Task.isCancelled else { return }
        date = .now
      }
    }
    .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
      date = .now
    }
  }
}
#endif
