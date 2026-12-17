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
  var camera = "X70"
  @Published private(set) var lastContact = UserDefaults.standard.object(forKey: "LastContact") as? Date
  private var state = DeliveryActivity.ContentState()
  private var staleDate: Date?
  private var revision: UInt64?
  private var activity: Activity<DeliveryActivity>?
  private var monitor: NWPathMonitor?
  func enable(routeChanged: @escaping (Bool) -> Void) {
    guard monitor == nil else { return }
    state = DeliveryActivity.ContentState()
    staleDate = nil
    revision = nil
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
    foreground()
    #if !targetEnvironment(simulator)
    Task {
      let center = UNUserNotificationCenter.current()
      if await center.notificationSettings().authorizationStatus == .notDetermined {
        _ = try? await center.requestAuthorization(options: [.alert])
      }
    }
    #endif
  }

  private var content: ActivityContent<DeliveryActivity.ContentState> {
    ActivityContent(state: state, staleDate: staleDate)
  }

  func foreground() {
    guard monitor != nil, activity == nil, UIApplication.shared.applicationState == .active,
      ActivityAuthorizationInfo().areActivitiesEnabled else { return }
    activity = try? Activity.request(attributes: DeliveryActivity(camera: camera), content: content)
  }

  func render(_ view: ActivityScreen) {
    guard monitor != nil, view.revision != revision else { return }
    revision = view.revision
    state = DeliveryActivity.ContentState(view)
    staleDate = view.staleAtMs.map { Date(timeIntervalSince1970: Double($0) / 1000) }
    if let date = state.lastContact {
      lastContact = date
      if state.phase == .complete { UserDefaults.standard.set(date, forKey: "LastContact") }
    }
    if view.queueChange {
      Diagnostics.shared.record("queueChange", ["depth": state.depth, "bytes": Int(view.received)])
    }
    if view.progressSample {
      Diagnostics.shared.record("progressSample", ["bytes": Int(view.received),
        "depth": state.depth, "speed": state.kilobytesPerSecond ?? 0])
    }
    if view.publish { publish(announce: view.notify) }
  }

  private func publish(announce: Bool = false) {
    let alert = announce && UIApplication.shared.applicationState != .active
    if let activity, activity.activityState == .active || activity.activityState == .stale {
      let update = content
      let notification = alert ? AlertConfiguration(title: "Camera Connected",
        body: "Ready to receive photos", sound: .default) : nil
      Task { await activity.update(update, alertConfiguration: notification) }
    } else if alert {
      let notice = UNMutableNotificationContent()
      notice.title = camera + " · Connected"
      notice.body = "Ready to receive photos"
      UNUserNotificationCenter.current().add(UNNotificationRequest(
        identifier: "incoming", content: notice, trigger: nil))
    }
  }

  func stop() {
    monitor?.cancel()
    monitor = nil
    if let activity { Task { await activity.end(nil, dismissalPolicy: .immediate) } }
    activity = nil
    UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["incoming"])
  }

  func reset() {
    stop()
    lastContact = nil
    UserDefaults.standard.removeObject(forKey: "LastContact")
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
    if let date = status.lastContact {
      LabeledContent("Last Contact") {
        TimelineView(.periodic(from: date, by: 1)) { context in
          if context.date.timeIntervalSince(date) < 2 { Text("Just now") }
          else { Text(date, format: .relative(presentation: .numeric, unitsStyle: .abbreviated)) }
        }.monospacedDigit()
      }
    }
  }
}
