import CompanionTypes
import ActivityKit
import SwiftUI
import UserNotifications

@MainActor final class TransferStatus: ObservableObject {
  typealias State = DeliveryActivity.ContentState
  static let shared = TransferStatus()
  var camera = "X70"
  @Published private(set) var lastContact = UserDefaults.standard.object(forKey: "LastContact") as? Date
  @Published private(set) var state: State?
  private var activity: Activity<DeliveryActivity>?
  private var lastUpdate = 0.0
  private var lastSample = 0.0
  private var notified = false
  private var enabled = false

  func enable() {
    guard !enabled else { return }
    enabled = true
    for old in Activity<DeliveryActivity>.activities {
      Task { await old.end(nil, dismissalPolicy: .immediate) }
    }
    #if !targetEnvironment(simulator)
    Task {
      let center = UNUserNotificationCenter.current()
      if await center.notificationSettings().authorizationStatus == .notDetermined {
        _ = try? await center.requestAuthorization(options: [.alert])
      }
    }
    #endif
  }

  // The system surfaces consume the same snapshot as the foreground app.
  func render(_ delivery: DeliveryScreen) {
    guard enabled else { return }
    if let ms = delivery.lastContactMs {
      let date = Date(timeIntervalSince1970: Double(ms) / 1000)
      if date != lastContact {
        lastContact = date
        if delivery.current == nil { UserDefaults.standard.set(date, forKey: "LastContact") }
      }
    }
    guard let photo = delivery.current else {
      guard var final = state else { return }
      if delivery.issue != nil { finish(nil); return }
      final.completed += final.depth
      final.depth = 0
      final.progress = 1
      final.kilobytesPerSecond = nil
      final.remainingSeconds = nil
      final.interrupted = false
      Diagnostics.shared.record("queueChange", ["depth": 0])
      finish(final)
      return
    }
    let now = ProcessInfo.processInfo.systemUptime
    let next = State(completed: Int(photo.completed), depth: Int(photo.depth),
      progress: photo.photoProgress,
      kilobytesPerSecond: photo.status == "Paused" ? 0 : photo.kilobytesPerSecond.map(Int.init),
      remainingSeconds: photo.remainingSeconds.map(Int.init),
      interrupted: photo.status == "Waiting for Camera" && delivery.issue != nil)
    guard next != state else { return }
    let changed = state?.depth != next.depth
    if changed {
      Diagnostics.shared.record("queueChange", ["depth": next.depth, "bytes": Int(photo.received)])
    }
    if photo.received > 0 && !notified {
        notified = true
        let notice = UNMutableNotificationContent()
        notice.title = camera + " · Incoming Photo"
        notice.body = next.depth == 1 ? "1 photo in queue" : "\(next.depth) photos in queue"
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "incoming", content: notice, trigger: nil))
      }
    if now - lastSample >= 1 && photo.received > 0 {
      lastSample = now
      Diagnostics.shared.record("progressSample", ["bytes": Int(photo.received),
        "depth": next.depth, "speed": next.kilobytesPerSecond ?? 0])
    }
    state = next
    guard notified else { return }
    if !changed && now - lastUpdate < 1 && activity != nil { return }
    lastUpdate = now
    let content = ActivityContent(state: next, staleDate: Date().addingTimeInterval(20))
    if let activity {
      Task { await activity.update(content) }
    } else if UIApplication.shared.applicationState == .active &&
                ActivityAuthorizationInfo().areActivitiesEnabled {
      activity = try? Activity.request(attributes: DeliveryActivity(camera: camera), content: content)
    }
  }

  private func finish(_ final: State?) {
    if let activity {
      let content = final.map { ActivityContent(state: $0, staleDate: nil) }
      Task { await activity.end(content, dismissalPolicy: final == nil ? .immediate : .after(.now.addingTimeInterval(8))) }
    }
    UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["incoming"])
    state = nil
    activity = nil
    notified = false
  }

  func stop() { enabled = false; finish(nil) }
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
