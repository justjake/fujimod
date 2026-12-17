import ActivityKit
import CompanionTypes
import Network
import SwiftUI
import UserNotifications

/// Presentation state for one paired receiver run. Crux owns all photo counts.
struct DeliverySession {
  typealias State = DeliveryActivity.ContentState
  private(set) var state = State()
  private(set) var announced = false
  private(set) var staleDate: Date?
  private var wifi: Bool?

  mutating func routeChanged(wifi next: Bool) {
    defer { wifi = next }
    if !next { state.switchedToWiFi = false }
    else if wifi == false && state.depth > 0 { state.switchedToWiFi = true }
  }

  mutating func hello(at date: Date) {
    guard !announced, state.depth == 0 else { return }
    announced = true
    set(State(phase: .connected, lastContact: date), at: date)
  }

  mutating func render(_ delivery: DeliveryScreen, at now: Date) {
    guard let photo = delivery.current else {
      guard state.depth > 0 else { return }
      if delivery.issue != nil {
        state.phase = .waiting
        staleDate = nil
        return
      }
      set(State(phase: .complete, completed: state.completed + state.depth,
                lastContact: state.lastContact), at: now)
      return
    }

    let contact = delivery.lastContactMs.map { Date(timeIntervalSince1970: Double($0) / 1000) }
    let phase: DeliveryActivity.Phase
    switch photo.status {
    case "Paused": phase = .paused
    case "Waiting for Camera" where delivery.issue != nil: phase = .waiting
    default: phase = .importing
    }
    announced = true
    let next = State(phase: phase, completed: Int(photo.completed), depth: Int(photo.depth),
      progress: photo.photoProgress, kilobytesPerSecond: photo.kilobytesPerSecond.map(Int.init),
      remainingSeconds: photo.remainingSeconds.map(Int.init), lastContact: contact ?? state.lastContact,
      switchedToWiFi: state.switchedToWiFi && contact == state.lastContact)
    if next != state { set(next, at: now) }
  }

  private mutating func set(_ next: State, at now: Date) {
    state = next
    staleDate = next.lifetime.map { now.addingTimeInterval($0) }
  }
}

@MainActor final class TransferStatus: ObservableObject {
  static let shared = TransferStatus()
  var camera = "X70"
  @Published private(set) var lastContact = UserDefaults.standard.object(forKey: "LastContact") as? Date
  private var session = DeliverySession()
  private var activity: Activity<DeliveryActivity>?
  private var monitor: NWPathMonitor?
  private var lastUpdate = 0.0
  private var lastSample = 0.0

  func enable() {
    guard monitor == nil else { return }
    session = DeliverySession()
    lastUpdate = 0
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
        let previous = self.session.state
        self.session.routeChanged(wifi: wifi)
        if self.session.state != previous { self.publish() }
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
    ActivityContent(state: session.state, staleDate: session.staleDate)
  }

  func foreground() {
    guard monitor != nil, activity == nil, UIApplication.shared.applicationState == .active,
      ActivityAuthorizationInfo().areActivitiesEnabled else { return }
    activity = try? Activity.request(attributes: DeliveryActivity(camera: camera), content: content)
  }

  func hello() {
    guard monitor != nil, !session.announced else { return }
    let now = Date()
    session.hello(at: now)
    lastContact = now
    publish(announce: true)
  }

  func render(_ delivery: DeliveryScreen) {
    guard monitor != nil else { return }
    let prior = session.state
    let announced = session.announced
    session.render(delivery, at: Date())
    let next = session.state
    guard next != prior else { return }
    if let date = next.lastContact {
      lastContact = date
      if next.phase == .complete { UserDefaults.standard.set(date, forKey: "LastContact") }
    }
    let now = ProcessInfo.processInfo.systemUptime
    if prior.depth != next.depth {
      Diagnostics.shared.record("queueChange", ["depth": next.depth, "bytes": Int(delivery.current?.received ?? 0)])
    }
    if let photo = delivery.current, photo.received > 0, now - lastSample >= 1 {
      lastSample = now
      Diagnostics.shared.record("progressSample", ["bytes": Int(photo.received),
        "depth": next.depth, "speed": next.kilobytesPerSecond ?? 0])
    }
    // Throttle byte samples only. A status change must always reach the widget.
    if next.phase == .importing && prior.phase == next.phase && prior.depth == next.depth &&
      prior.completed == next.completed && now - lastUpdate < 1 && next.progress < 1 { return }
    lastUpdate = now
    publish(announce: !announced && session.announced)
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
