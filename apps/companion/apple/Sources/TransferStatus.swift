import ActivityKit
import SwiftUI
import UserNotifications

@_cdecl("fm_phone_delivery")
public func deliveryUpdate(_ event: UInt32, _ depth: UInt32, _ bytes: UInt32) {
  DispatchQueue.main.async {
    if event == 101 {
      PCImport.shared.learn(bytes)
      return
    }
    TransferStatus.shared.receive(event, depth: Int(depth), bytes: Int(bytes))
  }
}

@MainActor final class TransferStatus: ObservableObject {
  typealias State = DeliveryActivity.ContentState
  static let shared = TransferStatus()
  var camera = "X70"
  @Published private(set) var lastContact = UserDefaults.standard.object(forKey: "LastContact") as? Date
  @Published private(set) var state: State?
  private var activity: Activity<DeliveryActivity>?
  private var sampleTime = 0.0, lastUpdate = 0.0, speed = 0.0
  private var size = 0, sampleBytes = 0
  private var lastSample = 0.0
  private var duplicate = false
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

  func receive(_ event: UInt32, depth: Int, bytes: Int) {
    guard enabled else { return }
    let now = ProcessInfo.processInfo.systemUptime
    if [1, 2, 3, 8, 9, 10].contains(event) {
      lastContact = Date()
      if event != 10 { UserDefaults.standard.set(lastContact, forKey: "LastContact") }
    }
    if event == 1 {
      Diagnostics.shared.record("queueChange", ["depth": depth, "bytes": bytes])
      lastSample = now
      let completed = state?.completed ?? 0
      size = bytes
      sampleBytes = 0
      sampleTime = now
      speed = 0
      duplicate = false
      state = State(completed: completed, depth: depth, progress: 0, interrupted: false)
      return
    }
    guard var next = state, size > 0 else { return }
    switch event {
    case 2:
      sampleTime = now
      if !notified {
        notified = true
        let notice = UNMutableNotificationContent()
        notice.title = camera + " · Incoming Photo"
        notice.body = next.depth == 1 ? "1 photo in queue" : "\(next.depth) photos in queue"
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "incoming", content: notice, trigger: nil))
      }
    case 3:
      next.progress = 1
      next.remainingSeconds = nil
      next.kilobytesPerSecond = nil
    case 5:
      duplicate = true
      return
    case 6:
      next.completed += 1
      next.depth -= 1
      next.progress = next.depth == 0 ? 1 : 0
      next.remainingSeconds = nil
      next.kilobytesPerSecond = nil
      if next.depth == 0 {
        Diagnostics.shared.record("queueChange", ["depth": 0])
        finish(next)
        return
      }
    case 7:
      next.interrupted = true
      next.kilobytesPerSecond = nil
      next.remainingSeconds = nil
    case 8, 9:
      Diagnostics.shared.record(event == 8 ? "cameraPause" : "cameraResume", ["depth": depth, "bytes": bytes])
      next.depth = depth
      next.kilobytesPerSecond = event == 8 ? 0 : nil
      next.remainingSeconds = nil
      sampleTime = now
      sampleBytes = bytes
      speed = 0
    case 10:
      if depth != next.depth { Diagnostics.shared.record("queueChange", ["depth": depth, "bytes": bytes]) }
      next.depth = depth
      next.progress = Double(bytes) / Double(size)
      let elapsed = now - sampleTime
      if bytes < size && elapsed >= 0.25 && bytes > sampleBytes {
        let rate = Double(bytes - sampleBytes) / elapsed
        speed = speed == 0 ? rate : speed + (rate - speed) * (1 - exp(-elapsed / 1.5))
        next.kilobytesPerSecond = max(1, Int((speed / 1000).rounded()))
        next.remainingSeconds = max(1, Int(ceil(Double(size - bytes) / speed)))
        sampleTime = now
        sampleBytes = bytes
      }
    default: return
    }
    if event == 10 && (now - lastSample >= 2 || bytes == size) {
      lastSample = now
      Diagnostics.shared.record("progressSample", ["bytes": bytes, "depth": depth, "speed": next.kilobytesPerSecond ?? 0])
    }
    if event == 6 { Diagnostics.shared.record("queueChange", ["depth": next.depth]) }
    state = next
    if event == 10 && now - lastUpdate < 1 && activity != nil { return }
    lastUpdate = now
    let content = ActivityContent(state: next, staleDate: Date().addingTimeInterval(20))
    if let activity {
      Task { await activity.update(content) }
    } else if !duplicate && UIApplication.shared.applicationState == .active &&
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
    size = 0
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
  let paired: Bool
  let progress: Double
  var body: some View {
    if paired, let s = status.state {
      let total = s.completed + s.depth
      VStack(alignment: .leading, spacing: 8) {
        LabeledContent("Queue") {
          Text("\(s.completed) of \(total) saved · \(s.depth) left")
        }
        ProgressView(value: (Double(s.completed) + s.progress) / Double(total)).tint(.green)
        LabeledContent("Current Photo") {
          Text(s.progress, format: .percent.precision(.fractionLength(0)))
        }.padding(.top, 5)
        ProgressView(value: s.progress)
        HStack {
          if s.interrupted { Text("Waiting for Camera") }
          else if s.kilobytesPerSecond == 0 { Text("Paused") }
          else if s.progress == 1 { Text("Saving to Photos") }
          else if let seconds = s.remainingSeconds {
            Text("\(Duration.seconds(seconds), format: .units(allowed: [.hours, .minutes, .seconds], width: .abbreviated, maximumUnitCount: 2)) remaining")
          }
          Spacer()
          if let rate = s.kilobytesPerSecond, rate > 0 { Text("\(rate) KB/s") }
        }.font(.subheadline).foregroundStyle(.secondary)
      }.monospacedDigit().padding(.vertical, 6)
    } else if !paired && progress > 0 && progress < 1 { ProgressView(value: progress) }
    if paired, let date = status.lastContact {
      LabeledContent("Last Contact") {
        TimelineView(.periodic(from: date, by: 1)) { context in
          if context.date.timeIntervalSince(date) < 2 { Text("Just now") }
          else { Text(date, format: .relative(presentation: .numeric, unitsStyle: .abbreviated)) }
        }.monospacedDigit()
      }
    }
  }
}
