import CompanionTypes
import SwiftUI

@MainActor final class PCImport: ObservableObject {
  static let shared = PCImport()
  @Published private(set) var bytes = 0
  @Published private(set) var size = 0
  @Published private(set) var speed = 0
  private var start = 0.0
  private var lastReport = 0.0
  func begin(register: Bool) {
    bytes = 0
    size = 0
    speed = 0
    start = 0
    Diagnostics.shared.record("pc.listen", ["registering": register ? 1 : 0])
  }
  func status(_ phase: String) -> String {
    switch phase {
    case "Registering": return "Waiting for camera registration"
    case "Listening": return "Ready for playback import"
    case "Idle" where bytes > 0 && bytes == size: return "Last transfer"
    default: return phase
    }
  }
  func render(_ delivery: DeliveryScreen) {
    guard let photo = delivery.current else {
      if start > 0 && delivery.issue == nil { bytes = size }
      start = 0
      return
    }
    let now = ProcessInfo.processInfo.systemUptime
    if start == 0 || photo.received < bytes {
      start = now
      lastReport = 0
    }
    size = Int(photo.size)
    bytes = Int(photo.received)
    speed = Int(photo.kilobytesPerSecond ?? 0)
    if now - lastReport >= 1 {
      Diagnostics.shared.record("pc.progress", ["bytes": bytes, "expected": size,
        "elapsedUs": Int((now - start) * 1e6), "speed": speed])
      lastReport = now
    }
  }
}

struct PCImportPanel: View {
  @EnvironmentObject private var session: Session
  @ObservedObject private var pc = PCImport.shared
  let destination: String
  let editable: Bool
  let progress: Double
  var body: some View {
    let v = session.view.connection.delivery
    LabeledContent("Destination", value: destination)
    LabeledContent("Camera IP") {
      if editable {
        TextField("Camera IP", text: Binding(get: { v.address }, set: { session.connect(.editAddress($0)) }), prompt: Text(v.peer ?? "Automatic").foregroundStyle(.secondary))
          .keyboardType(.decimalPad).autocorrectionDisabled()
          .multilineTextAlignment(.trailing).monospacedDigit()
      } else { Text(v.address.isEmpty ? (v.peer ?? "Automatic") : v.address).monospacedDigit() }
    }
    if pc.size > 0 {
      VStack(spacing: 8) {
        LabeledContent(pc.bytes < pc.size ? "Current photo" : "Last photo") {
          Text("\(pc.speed.formatted()) KB/s").fontWeight(.semibold)
        }
        ProgressView(value: Double(pc.bytes) / Double(pc.size))
        LabeledContent("Received", value: String(format: "%.2f / %.2f MB", Double(pc.bytes)/1e6, Double(pc.size)/1e6))
          .font(.footnote).foregroundStyle(.secondary)
        if progress > 0 && progress < 1 {
          LabeledContent("Batch", value: progress.formatted(.percent))
          ProgressView(value: progress).tint(.green)
        }
      }.monospacedDigit()
    }
  }
}
