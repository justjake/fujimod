import SwiftUI

struct Delivery {
  let camera: String
  let state: DeliveryActivity.ContentState
  let phase: DeliveryActivity.Phase

  init(camera: String, state: DeliveryActivity.ContentState, stale: Bool) {
    self.camera = camera
    self.state = state
    phase = state.displayPhase(stale: stale)
  }

  var completed: Int { max(0, state.completed) }
  var finished: Bool { phase == .complete }
  var active: Bool { phase == .importing }
  var waiting: Bool { phase == .waiting || phase == .disconnected || phase == .overdue }
  var standby: Bool { phase == .listening || phase == .connected || phase == .standby }
  var photo: Double { state.progress.isFinite ? min(1, max(0, state.progress)) : 0 }
  var total: Int { completed + state.depth }
  var photoTitle: String { state.filename.flatMap { $0.isEmpty ? nil : $0 } ?? "Photo" }
  func batch(at fraction: Double) -> Double {
    finished ? 1 : min(1, (Double(completed) + fraction) / Double(max(1, total)))
  }

  var status: LocalizedStringKey {
    switch phase {
    case .standby: "Standby"
    case .overdue: "Camera Contact Overdue"
    case .listening: "Listening"
    case .connected: "Connected"
    case .importing: "Importing"
    case .paused: "Paused"
    case .waiting: "Waiting for Camera"
    case .disconnected: "Check Personal Hotspot"
    case .complete: "Import Complete"
    }
  }

  var symbol: String {
    switch phase {
    case .standby: "clock"
    case .overdue: "exclamationmark.triangle.fill"
    case .listening: "dot.radiowaves.left.and.right"
    case .connected: "personalhotspot"
    case .importing: "photo.badge.arrow.down.fill"
    case .paused: "pause.circle.fill"
    case .waiting: "clock.fill"
    case .disconnected: "personalhotspot.slash"
    case .complete: "checkmark.circle.fill"
    }
  }

  var compactSymbol: String { active ? "arrow.down.circle.fill" : symbol }
  var tint: Color {
    switch phase {
    case .listening, .importing, .standby: .blue
    case .connected, .complete: .green
    default: .orange
    }
  }
}

struct LastContact: View {
  let transfer: Delivery
  var body: some View {
    if let date = transfer.state.lastContact, transfer.phase != .connected {
      Text("Last contact \(date, style: .relative)").font(.caption).foregroundStyle(.secondary)
    }
  }
}

// Camera supplies the original byte count. The Lock Screen and expanded
// Dynamic Island use the same meters without the extra detail.
struct DeliveryProgress: View {
  let transfer: Delivery
  var size: Int?
  var status: String?
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    let expanded = size != nil
    let moving = !reduceMotion && transfer.active && transfer.photo < 1
    Readout(transfer: transfer, size: size, status: status,
            photo: transfer.photo, speed: Double(transfer.state.kilobytesPerSecond ?? 0))
      .animation(moving ? .linear(duration: expanded ? 0.14 : 0.9) : nil, value: transfer.photo)
      .id(transfer.completed)
      .font(expanded ? .subheadline : .caption.weight(.medium))
      .monospacedDigit()
  }
}

// Interpolate between received samples only. A stalled socket holds its
// last fraction. Changing the photo or camera starts a fresh interpolation.
private struct Readout: View, Animatable {
  let transfer: Delivery
  let size: Int?
  let status: String?
  var photo: Double
  var speed: Double
  var animatableData: AnimatablePair<Double, Double> {
    get { .init(photo, speed) }
    set { photo = newValue.first; speed = newValue.second }
  }

  var body: some View {
    let expanded = size != nil
    VStack(alignment: .leading, spacing: expanded ? 12 : 7) {
      if !transfer.finished {
        meter(photo, tint: transfer.tint) {
          Text(verbatim: transfer.photoTitle).lineLimit(1).truncationMode(.middle).foregroundStyle(.secondary)
          Spacer(minLength: 4)
          if let size, size > 0 {
            let mb = Double(size) / 1e6
            Text("\(mb * photo, format: .number.precision(.fractionLength(2))) / \(mb, format: .number.precision(.fractionLength(2))) MB")
              .font(.caption).foregroundStyle(.secondary)
          }
          Text(photo, format: .percent.precision(.fractionLength(0))).fixedSize()
        }
      }
      meter(transfer.batch(at: photo), tint: transfer.active ? .teal : transfer.tint) {
        Text("Queue").foregroundStyle(.secondary)
        Spacer(minLength: 4)
        Text("\(transfer.completed) of \(transfer.total)")
      }
      if transfer.waiting && !expanded {
        LastContact(transfer: transfer)
      } else if let status, status != "Receiving" {
        Text(status).foregroundStyle(.secondary)
      } else if transfer.active {
        metrics
      }
    }
  }

  private func meter(_ fraction: Double, tint: Color, @ViewBuilder label: () -> some View) -> some View {
    VStack(spacing: size == nil ? 3 : 6) {
      HStack(alignment: .firstTextBaseline, spacing: 6, content: label)
      Capsule().fill(.quaternary)
        .overlay {
          Capsule().fill(tint).scaleEffect(x: fraction, y: 1, anchor: .leading)
        }
        .frame(height: size == nil ? 4 : 6)
        .accessibilityHidden(true)
    }
    .accessibilityElement(children: .combine)
  }

  @ViewBuilder private var metrics: some View {
    if transfer.state.kilobytesPerSecond != nil || transfer.state.remainingSeconds != nil {
      HStack(spacing: 6) {
        if transfer.state.kilobytesPerSecond != nil {
          let rate = Int(speed.rounded())
          Text("\(rate, format: .number) KB/s")
            .accessibilityLabel("\(rate) kilobytes per second")
        }
        Spacer(minLength: 0)
        if let seconds = transfer.state.remainingSeconds, transfer.state.kilobytesPerSecond != 0 {
          Text("\(Duration.seconds(seconds), format: .units(allowed: [.hours, .minutes, .seconds], width: .abbreviated, maximumUnitCount: 2)) remaining")
            .multilineTextAlignment(.trailing)
        }
      }.foregroundStyle(.secondary)
    }
  }
}
