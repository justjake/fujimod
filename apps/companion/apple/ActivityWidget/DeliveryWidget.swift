import ActivityKit
import SwiftUI
import WidgetKit

@main
struct DeliveryWidget: Widget {
  var body: some WidgetConfiguration {
    ActivityConfiguration(for: DeliveryActivity.self) { context in
      let transfer = Delivery(context)
      DeliveryPanel(transfer: transfer)
        .widgetURL(DeliveryActivity.cameraURL)
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .activitySystemActionForegroundColor(.primary)
    } dynamicIsland: { context in
      let transfer = Delivery(context)
      return DynamicIsland {
        DynamicIslandExpandedRegion(.bottom) {
          DeliveryPanel(transfer: transfer).padding(.horizontal, 6)
        }
      } compactLeading: {
        Image(systemName: transfer.compactSymbol)
          .foregroundStyle(transfer.tint)
          .accessibilityLabel(transfer.status)
      } compactTrailing: {
        CompactValue(transfer: transfer)
      } minimal: {
        if transfer.active {
          Gauge(value: transfer.photo) {
            Text("Photo")
          }
          .gaugeStyle(.accessoryCircularCapacity)
          .tint(transfer.tint)
          .accessibilityValue(Text(transfer.photo, format: .percent))
        } else {
          Image(systemName: transfer.compactSymbol)
            .foregroundStyle(transfer.tint)
            .accessibilityLabel(transfer.status)
        }
      }
      .widgetURL(DeliveryActivity.cameraURL)
      .keylineTint(transfer.tint)
    }
  }
}

private struct Delivery {
  let camera: String
  let state: DeliveryActivity.ContentState
  let phase: DeliveryActivity.Phase

  init(_ context: ActivityViewContext<DeliveryActivity>) {
    self.init(camera: context.attributes.camera, state: context.state, stale: context.isStale)
  }

  init(camera: String, state: DeliveryActivity.ContentState, stale: Bool) {
    self.camera = camera
    self.state = state
    phase = state.displayPhase(stale: stale)
  }

  var completed: Int { max(0, state.completed) }
  var finished: Bool { phase == .complete }
  var active: Bool { phase == .importing }
  var waiting: Bool { phase == .waiting || phase == .disconnected }
  var standby: Bool { phase == .listening || phase == .connected }
  var photo: Double { state.progress.isFinite ? min(1, max(0, state.progress)) : 0 }
  var total: Int { completed + state.depth }
  var batch: Double { finished ? 1 : (Double(completed) + photo) / Double(max(1, total)) }

  var status: LocalizedStringKey {
    switch phase {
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
    case .listening, .importing: .blue
    case .connected, .complete: .green
    default: .orange
    }
  }
}

private struct CompactValue: View {
  let transfer: Delivery
  var body: some View {
    Group {
      switch transfer.phase {
      case .connected: Image(systemName: "checkmark").foregroundStyle(transfer.tint)
      case .listening where transfer.completed == 0: Image(systemName: "ellipsis")
      case .listening, .complete:
        Text(transfer.completed, format: .number)
          .accessibilityLabel("\(transfer.completed) photos imported")
      case .waiting, .disconnected:
        Image(systemName: "exclamationmark").foregroundStyle(transfer.tint)
      case .paused, .importing:
        Text(transfer.photo, format: .percent.precision(.fractionLength(0)))
          .accessibilityLabel("Photo \(transfer.photo, format: .percent)")
      }
    }.font(.caption.weight(.semibold)).monospacedDigit()
  }
}

private struct DeliveryPanel: View {
  let transfer: Delivery
  var body: some View {
    if transfer.standby {
      HStack(spacing: 12) {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
          StatusIcon(transfer: transfer)
          VStack(alignment: .leading, spacing: 3) {
            CameraName(transfer: transfer)
            StatusLabel(transfer: transfer)
            if transfer.completed > 0 {
              Text("\(transfer.completed) photos imported").font(.caption)
            }
            LastContact(transfer: transfer)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)

        if let image = illustration {
          Image(uiImage: image).renderingMode(.original).resizable().scaledToFit()
            .frame(maxWidth: 100, maxHeight: 58)
            .accessibilityHidden(true)
        }
      }
    } else {
      VStack(alignment: .leading, spacing: 9) {
        DeliveryHeader(transfer: transfer)
        DeliveryProgress(transfer: transfer)
      }
    }
  }

  private var illustration: UIImage? {
    let model = transfer.camera.uppercased().filter { $0.isLetter || $0.isNumber }
    guard let name = ["X70", "X100T"].first(where: {
      model == $0 || model == "FUJIFILM" + $0
    }) else { return nil }
    return UIImage(named: name)
  }
}

private struct LastContact: View {
  let transfer: Delivery
  var body: some View {
    if let date = transfer.state.lastContact, transfer.phase != .connected {
      Text("Last contact \(date, style: .relative)").font(.caption).foregroundStyle(.secondary)
    }
  }
}

private struct StatusIcon: View {
  let transfer: Delivery

  var body: some View {
    Image(systemName: transfer.symbol)
      .font(.headline)
      .foregroundStyle(transfer.tint)
      .accessibilityHidden(true)
  }
}

private struct CameraName: View {
  let transfer: Delivery

  var body: some View {
    Text(transfer.camera).font(.headline).lineLimit(1).truncationMode(.middle)
  }
}

private struct StatusLabel: View {
  let transfer: Delivery

  var body: some View {
    Text(transfer.status)
      .font(.subheadline.weight(.medium))
      .foregroundStyle(transfer.active ? Color.secondary : transfer.tint)
      .multilineTextAlignment(.leading)
      .fixedSize(horizontal: false, vertical: true)
  }
}

private struct DeliveryHeader: View {
  let transfer: Delivery

  var body: some View {
    HStack(alignment: .firstTextBaseline, spacing: 8) {
      StatusIcon(transfer: transfer)
      CameraName(transfer: transfer)
      StatusLabel(transfer: transfer).layoutPriority(1)
    }
    .accessibilityElement(children: .combine)
  }
}

private struct DeliveryProgress: View {
  let transfer: Delivery

  var body: some View {
    VStack(alignment: .leading, spacing: 7) {
      if !transfer.finished {
        Meter(title: "Photo", fraction: transfer.photo, tint: transfer.tint) {
          Text(transfer.photo, format: .percent.precision(.fractionLength(0)))
        }
      }
      Meter(title: "Queue", fraction: transfer.batch, tint: transfer.active ? .teal : transfer.tint) {
        Text("\(transfer.completed) of \(transfer.total)")
      }
      if transfer.waiting {
        LastContact(transfer: transfer)
      } else if transfer.active {
        Metrics(state: transfer.state)
      }
    }
    .font(.caption.weight(.medium))
    .monospacedDigit()
  }
}

private struct Meter<Value: View>: View {
  let title: LocalizedStringKey
  let fraction: Double
  let tint: Color
  @ViewBuilder let value: () -> Value

  var body: some View {
    VStack(spacing: 3) {
      HStack {
        Text(title).foregroundStyle(.secondary)
        Spacer(minLength: 4)
        value()
      }
      ProgressView(value: fraction)
        .progressViewStyle(.linear)
        .tint(tint)
        .accessibilityHidden(true)
    }
    .accessibilityElement(children: .combine)
  }
}

private struct Metrics: View {
  let state: DeliveryActivity.ContentState

  @ViewBuilder var body: some View {
    if (state.kilobytesPerSecond ?? -1) >= 0 || (state.remainingSeconds ?? -1) >= 0 {
      values
    }
  }

  private var values: some View {
    HStack(spacing: 6) {
      if let rate = state.kilobytesPerSecond, rate >= 0 {
        Text("\(rate, format: .number) KB/s")
          .accessibilityLabel("\(rate) kilobytes per second")
      }
      Spacer(minLength: 0)
      if let seconds = state.remainingSeconds, seconds >= 0, state.kilobytesPerSecond != 0 {
        let duration = Duration.seconds(seconds)
        Text("\(duration, format: .units(allowed: [.hours, .minutes, .seconds], width: .abbreviated, maximumUnitCount: 2)) remaining")
          .multilineTextAlignment(.trailing)
      }
    }
    .foregroundStyle(.secondary)
  }
}
