import ActivityKit
import CompanionTypes
import Network
import SwiftUI
import UserNotifications

extension DeliveryActivity.ContentState {
  init(_ v: ActivityScreen, filename: String? = nil) {
    self.init(phase: DeliveryActivity.Phase(rawValue: v.displayPhase) ?? .listening,
              filename: filename, completed: Int(v.completed), depth: Int(v.depth), progress: v.progress,
              kilobytesPerSecond: v.kilobytesPerSecond.map(Int.init),
              remainingSeconds: v.remainingSeconds.map(Int.init),
              lastContact: v.lastContactMs.map { Date(timeIntervalSince1970: Double($0) / 1000) },
              stalePhase: DeliveryActivity.Phase(rawValue: v.stalePhase) ?? .listening)
  }
}

@MainActor final class TransferStatus: ObservableObject {
  static let shared = TransferStatus()
  private static let contactsKey = "LastContactByCamera"
  private(set) var contacts = UserDefaults.standard.dictionary(forKey: TransferStatus.contactsKey) as? [String: Date] ?? [:]
  private var receivers: [String: Receiver] = [:]
  private var monitor: NWPathMonitor?

  // Crux can render the camera list before the worker's receive effect runs.
  private var pending: ConnectionScreen?

  @MainActor private final class Receiver {
    let notificationID: String
    var name: String
    var illustration: String?
    var endpoint: String?
    var revision: UInt64?
    var content: ActivityContent<DeliveryActivity.ContentState>
    var activity: Activity<DeliveryActivity>?

    init(_ profile: CameraProfile, _ camera: ReceiverCamera) {
      notificationID = "incoming." + profile.id
      name = profile.name
      illustration = profile.illustration
      content = Self.content(for: camera)
    }

    static func content(for camera: ReceiverCamera) -> ActivityContent<DeliveryActivity.ContentState> {
      ActivityContent(state: DeliveryActivity.ContentState(camera.activity, filename: camera.current?.filename),
        staleDate: camera.activity.staleAtMs.map { Date(timeIntervalSince1970: Double($0) / 1000) })
    }

    func start() {
      guard activity == nil, UIApplication.shared.applicationState == .active,
        ActivityAuthorizationInfo().areActivitiesEnabled else { return }
      activity = try? Activity.request(attributes: DeliveryActivity(camera: name, illustration: illustration), content: content)
    }

    func end() {
      if let activity { Task { await activity.end(nil, dismissalPolicy: .immediate) } }
      activity = nil
      let center = UNUserNotificationCenter.current()
      center.removePendingNotificationRequests(withIdentifiers: [notificationID])
      center.removeDeliveredNotifications(withIdentifiers: [notificationID])
    }

    func publish(announce: Bool) {
      let alert = announce && UIApplication.shared.applicationState != .active
      if let activity, activity.activityState == .active || activity.activityState == .stale {
        let update = content
        let notification = alert ? AlertConfiguration(title: "\(name) · Connected",
          body: "Ready to receive photos", sound: .default) : nil
        Task { await activity.update(update, alertConfiguration: notification) }
      } else if alert {
        let notice = UNMutableNotificationContent()
        notice.title = name + " · Connected"
        notice.body = "Ready to receive photos"
        UNUserNotificationCenter.current().add(UNNotificationRequest(
          identifier: notificationID, content: notice, trigger: nil))
      }
    }
  }

  func enable(routeChanged: @escaping (Bool) -> Void) {
    guard monitor == nil else { return }
    for old in Activity<DeliveryActivity>.activities {
      Task { await old.end(nil, dismissalPolicy: .immediate) }
    }
    let route = NWPathMonitor()
    monitor = route
    route.pathUpdateHandler = { [weak self, weak route] path in
      guard path.status == .satisfied else { return }
      let wifi = path.usesInterfaceType(.wifi)
      Task { @MainActor in
        guard let self, let route, self.monitor === route else { return }
        routeChanged(wifi)
      }
    }
    route.start(queue: .main)
    if let pending { render(pending) }
    pending = nil
    #if !targetEnvironment(simulator)
    Task {
      let center = UNUserNotificationCenter.current()
      if await center.notificationSettings().authorizationStatus == .notDetermined {
        _ = try? await center.requestAuthorization(options: [.alert])
        ContactAlerts.shared.refresh()
      }
    }
    #endif
  }

  func foreground() {
    ContactAlerts.shared.refresh()
    for receiver in receivers.values { receiver.start() }
  }

  func render(_ view: ConnectionScreen) {
    let ids = Set(view.cameras.flatMap { [$0.sync?.id, $0.playback?.id].compactMap { $0 } })
    if !contacts.keys.allSatisfy(ids.contains), view.canSetup, !view.cameras.isEmpty {
      contacts = contacts.filter { ids.contains($0.key) }
      UserDefaults.standard.set(contacts, forKey: Self.contactsKey)
    }
    if view.book != nil { updateContactAlerts(view.cameras) }
    if monitor == nil {
      pending = view
    } else {
      update(view.cameras)
    }
  }

  private func updateContactAlerts(_ cameras: [CameraProfile]) {
    var paired: [String: Set<String>] = [:]
    var authenticated: [String: Int64] = [:]
    var projections: [String: ContactExpectation] = [:]
    for profile in cameras {
      let endpoints = [profile.sync, profile.playback].compactMap { $0 }
      paired[profile.id] = Set(endpoints.map(\.id))
      authenticated[profile.id] = endpoints.compactMap { $0.activity.lastContactMs }.max()
      guard let camera = profile.playbackActive ? profile.playback : profile.sync else { continue }
      projections[profile.id] = ContactExpectation(camera: profile.id, endpoint: camera.id,
        name: profile.name, expectAtMs: camera.activity.expectAtMs,
        alertAtMs: camera.activity.alertAtMs, lastContactMs: camera.activity.lastContactMs)
    }
    ContactAlerts.shared.render(projections, pairedEndpoints: paired, authenticatedContacts: authenticated)
  }

  private func update(_ cameras: [CameraProfile]) {
    let ids = Set(cameras.filter { $0.sync != nil || $0.playback != nil }.map(\.id))
    for id in receivers.keys where !ids.contains(id) {
      receivers.removeValue(forKey: id)?.end()
    }
    for profile in cameras {
      guard let camera = profile.playbackActive ? profile.playback : profile.sync else { continue }
      let view = camera.activity
      let receiver: Receiver
      if let existing = receivers[profile.id] {
        receiver = existing
        if receiver.name != profile.name || receiver.illustration != profile.illustration {
          // Activity attributes are immutable.
          receiver.end()
          receiver.name = profile.name
          receiver.illustration = profile.illustration
          receiver.revision = nil
        }
        guard receiver.endpoint != camera.id || receiver.revision != view.revision else { continue }
        receiver.content = Receiver.content(for: camera)
      } else {
        receiver = Receiver(profile, camera)
        receivers[profile.id] = receiver
      }
      receiver.endpoint = camera.id
      receiver.revision = view.revision
      let state = receiver.content.state
      if let date = state.lastContact {
        contacts[camera.id] = date
        if state.phase == .complete {
          var saved = UserDefaults.standard.dictionary(forKey: Self.contactsKey) ?? [:]
          saved[camera.id] = date
          UserDefaults.standard.set(saved, forKey: Self.contactsKey)
        }
      }
      if view.queueChange {
        Diagnostics.shared.record("queueChange", ["depth": state.depth, "bytes": Int(view.received)])
      }
      if view.progressSample {
        Diagnostics.shared.record("progressSample", ["bytes": Int(view.received),
          "depth": state.depth, "speed": state.kilobytesPerSecond ?? 0])
      }
      if view.publish { receiver.publish(announce: view.notify) }
      receiver.start()
    }
  }

  func stop() {
    ContactAlerts.shared.stop()
    monitor?.cancel()
    monitor = nil
    pending = nil
    for receiver in receivers.values { receiver.end() }
    receivers.removeAll()
  }

}

struct TransferDetails: View {
  let camera: ReceiverCamera?
  var body: some View {
    if let camera {
      let current = camera.current
      let state = DeliveryActivity.ContentState(camera.activity, filename: current?.filename)
      let transfer = Delivery(camera: camera.name, state: state, stale: false)
      if transfer.total > 0 && (current != nil || transfer.finished) {
        DeliveryProgress(transfer: transfer, size: Int(current?.size ?? 0), status: current?.status)
          .id(camera.id)
          .padding(.vertical, 5)
      }
      MissedContactPrompt(endpoint: camera.id)
      if let issue = camera.issue { Text(issue).foregroundStyle(.orange) }
    }
    LabeledContent("Last Contact") {
      if let camera, let date = camera.lastContactMs.map({ Date(timeIntervalSince1970: Double($0) / 1000) })
        ?? TransferStatus.shared.contacts[camera.id] {
        Text(date, style: .relative).monospacedDigit()
      } else { Text("Never") }
    }
  }
}
