import ActivityKit
import CompanionTypes
import Network
import SwiftUI
import UserNotifications

extension DeliveryActivity.ContentState {
  init(_ v: ActivityScreen) {
    self.init(phase: DeliveryActivity.Phase(rawValue: v.displayPhase) ?? .listening,
              completed: Int(v.completed), depth: Int(v.depth), progress: v.progress,
              kilobytesPerSecond: v.kilobytesPerSecond.map(Int.init),
              remainingSeconds: v.remainingSeconds.map(Int.init),
              lastContact: v.lastContactMs.map { Date(timeIntervalSince1970: Double($0) / 1000) },
              stalePhase: DeliveryActivity.Phase(rawValue: v.stalePhase) ?? .listening)
  }
}

@MainActor final class TransferStatus: ObservableObject {
  static let shared = TransferStatus()
  @Published private(set) var selectedLastContact: Date?
  private static let contactsKey = "LastContactByCamera"
  private var contacts = UserDefaults.standard.dictionary(forKey: TransferStatus.contactsKey) as? [String: Date] ?? [:]
  private var receivers: [String: Receiver] = [:]
  private var monitor: NWPathMonitor?

  // Crux can render the camera list before the worker's receive effect runs.
  private var pending: ConnectionScreen?

  @MainActor private final class Receiver {
    let notificationID: String
    var name: String
    var revision: UInt64?
    var content: ActivityContent<DeliveryActivity.ContentState>
    var activity: Activity<DeliveryActivity>?

    init(_ camera: ReceiverCamera) {
      notificationID = "incoming." + camera.id
      name = camera.name
      content = Self.content(for: camera.activity)
    }

    static func content(for view: ActivityScreen) -> ActivityContent<DeliveryActivity.ContentState> {
      ActivityContent(state: DeliveryActivity.ContentState(view),
        staleDate: view.staleAtMs.map { Date(timeIntervalSince1970: Double($0) / 1000) })
    }

    func start() {
      guard activity == nil, UIApplication.shared.applicationState == .active,
        ActivityAuthorizationInfo().areActivitiesEnabled else { return }
      activity = try? Activity.request(attributes: DeliveryActivity(camera: name), content: content)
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
      }
    }
    #endif
  }

  func foreground() {
    for receiver in receivers.values { receiver.start() }
  }

  func render(_ view: ConnectionScreen) {
    let ids = Set(view.cameras.map(\.id))
    if !contacts.keys.allSatisfy(ids.contains), view.canSetup, !view.cameras.isEmpty {
      contacts = contacts.filter { ids.contains($0.key) }
      UserDefaults.standard.set(contacts, forKey: Self.contactsKey)
    }
    if monitor == nil {
      pending = view
    } else {
      update(view.cameras)
    }
    let date = view.camera.flatMap { contacts[$0] }
    if selectedLastContact != date { selectedLastContact = date }
  }

  private func update(_ cameras: [ReceiverCamera]) {
    let ids = Set(cameras.map(\.id))
    for id in receivers.keys where !ids.contains(id) {
      receivers.removeValue(forKey: id)?.end()
    }
    for camera in cameras {
      let view = camera.activity
      let receiver: Receiver
      if let existing = receivers[camera.id] {
        receiver = existing
        if receiver.name != camera.name {
          // Activity attributes are immutable.
          receiver.end()
          receiver.name = camera.name
          if receiver.revision == view.revision { receiver.start() }
        }
        guard receiver.revision != view.revision else { continue }
        receiver.content = Receiver.content(for: view)
      } else {
        receiver = Receiver(camera)
        receivers[camera.id] = receiver
      }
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
    monitor?.cancel()
    monitor = nil
    pending = nil
    for receiver in receivers.values { receiver.end() }
    receivers.removeAll()
  }

}

struct TransferDetails: View {
  @ObservedObject private var status = TransferStatus.shared
  let delivery: DeliveryScreen
  var body: some View {
    if let s = delivery.current {
      let total = s.total
      VStack(alignment: .leading, spacing: 8) {
        LabeledContent("Queue") {
          Text("\(s.completed) of \(total) saved · \(s.depth) left")
        }
        ProgressView(value: s.queueProgress).tint(.green)
        LabeledContent("Current Photo") {
          Text(s.photoProgress, format: .percent.precision(.fractionLength(0)))
        }.padding(.top, 5)
        ProgressView(value: s.photoProgress)
        HStack {
          if s.status != "Receiving" { Text(s.status) }
          else if let seconds = s.remainingSeconds {
            Text("\(Duration.seconds(Int64(seconds)), format: .units(allowed: [.hours, .minutes, .seconds], width: .abbreviated, maximumUnitCount: 2)) remaining")
          }
          Spacer()
          if let rate = s.kilobytesPerSecond, rate > 0 { Text("\(rate) KB/s") }
        }.font(.subheadline).foregroundStyle(.secondary)
      }.monospacedDigit().padding(.vertical, 6)
    }
    if let date = status.selectedLastContact {
      LabeledContent("Last Contact") {
        TimelineView(.periodic(from: date, by: 1)) { context in
          if context.date.timeIntervalSince(date) < 2 { Text("Just now") }
          else { Text(date, format: .relative(presentation: .numeric, unitsStyle: .abbreviated)) }
        }.monospacedDigit()
      }
    }
  }
}
