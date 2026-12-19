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
  static let shared = ContactAlerts(center: LocalContactAlertCenter())
  @Published private(set) var expectations: [String: ContactExpectation] = [:]
  @Published private(set) var cameraRequested = false
  @Published private var dismissed: [String: String] = [:]
  private let center: ContactAlertCenter
  private let now: () -> Date
  private var installed: [String: ContactExpectation] = [:]
  private var operation: Task<Void, Never>?
  private var generation = 0

  init(center: ContactAlertCenter, now: @escaping () -> Date = Date.init) {
    self.center = center
    self.now = now
  }

  // Install at App initialization so a notification that launches the app can
  // route to Camera after Root subscribes to cameraRequested.
  func install() { UNUserNotificationCenter.current().delegate = self }
  func consumedCameraRequest() { cameraRequested = false }

  func update(_ next: [String: ContactExpectation], refresh: Bool = false) {
    guard refresh || expectations != next else { return }
    expectations = next
    dismissed = dismissed.filter { next[$0.key]?.token == $0.value }
    reconcile(refresh: refresh)
  }

  func prompt(endpoint: String, at date: Date) -> ContactExpectation? {
    expectations.values.first {
      $0.endpoint == endpoint && $0.overdue(at: date) && dismissed[$0.camera] != $0.token
    }
  }

  func dismiss(_ expectation: ContactExpectation) {
    guard expectations[expectation.camera]?.token == expectation.token else { return }
    dismissed[expectation.camera] = expectation.token
    reconcile(refresh: false)
  }

  func isCurrent(_ request: UNNotificationRequest) -> Bool {
    guard let camera = request.content.userInfo["camera"] as? String,
      let expectation = expectations[camera], request.identifier == expectation.identifier,
      expectation.matches(request.content.userInfo), expectation.overdue(at: now()),
      dismissed[camera] != expectation.token else { return false }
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
      let desired = expectations.filter { dismissed[$0.key] != $0.value.token }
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

  func settled() async { await operation?.value }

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
      if response.actionIdentifier == UNNotificationDefaultActionIdentifier {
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

  var body: some View {
    TimelineView(.periodic(from: .now, by: 1)) { context in
      if let expectation = alerts.prompt(endpoint: endpoint, at: context.date) {
        VStack(alignment: .leading, spacing: 10) {
          Label("Camera Contact Overdue", systemImage: "exclamationmark.triangle.fill")
            .foregroundStyle(.orange)
          Button("Open Personal Hotspot") { Task { await shortcuts.request(.hotspot) } }
          Button("Open Hotspot and Return") { Task { await shortcuts.request(.recovery) } }
          Button("Dismiss", role: .cancel) { alerts.dismiss(expectation) }
        }.buttonStyle(.borderless).padding(.vertical, 5)
      }
    }
  }
}
#endif
