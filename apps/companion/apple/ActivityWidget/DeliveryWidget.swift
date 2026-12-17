import ActivityKit
import SwiftUI
import WidgetKit

@main
struct DeliveryWidget: Widget {
  var body: some WidgetConfiguration {
    ActivityConfiguration(for: DeliveryActivity.self) { context in
      let transfer = Delivery(context)
      VStack(spacing: 9) {
        DeliveryHeader(transfer: transfer)
        DeliveryProgress(transfer: transfer)
      }
      .padding(.horizontal, 16)
      .padding(.vertical, 12)
      .activitySystemActionForegroundColor(.primary)
    } dynamicIsland: { context in
      let transfer = Delivery(context)
      return DynamicIsland {
        DynamicIslandExpandedRegion(.leading) {
          CameraLabel(transfer: transfer)
        }
        DynamicIslandExpandedRegion(.trailing) {
          StatusLabel(transfer: transfer)
        }
        DynamicIslandExpandedRegion(.bottom) {
          DeliveryProgress(transfer: transfer)
            .padding(.horizontal, 6)
            .padding(.top, 4)
        }
      } compactLeading: {
        Image(systemName: transfer.symbol)
          .foregroundStyle(transfer.tint)
          .accessibilityLabel(transfer.status)
      } compactTrailing: {
        if transfer.finished {
          Text(transfer.completed, format: .number)
            .accessibilityLabel("\(transfer.completed) photos imported")
        } else {
          Text(transfer.photo, format: .percent.precision(.fractionLength(0)))
            .font(.caption.weight(.semibold)).monospacedDigit()
            .accessibilityLabel("Photo \(transfer.photo, format: .percent)")
        }
      } minimal: {
        if transfer.active {
          Gauge(value: transfer.photo) {
            Text("Photo")
          }
          .gaugeStyle(.accessoryCircularCapacity)
          .tint(transfer.tint)
          .accessibilityValue(Text(transfer.photo, format: .percent))
        } else {
          Image(systemName: transfer.symbol)
            .foregroundStyle(transfer.tint)
            .accessibilityLabel(transfer.status)
        }
      }
      .keylineTint(transfer.tint)
    }
  }
}

private struct Delivery {
  let camera: String
  let state: DeliveryActivity.ContentState
  let stale: Bool

  init(_ context: ActivityViewContext<DeliveryActivity>) {
    camera = context.attributes.camera
    state = context.state
    stale = context.isStale
  }

  var completed: Int { max(0, state.completed) }
  var finished: Bool { state.depth == 0 }
  var photo: Double {
    if finished { return 1 }
    return state.progress.isFinite ? min(1, max(0, state.progress)) : 0
  }

  var total: Int { completed + state.depth }

  var batch: Double {
    if finished { return 1 }
    return (Double(completed) + photo) / Double(total)
  }

  var waiting: Bool { stale || state.interrupted }
  var paused: Bool { state.kilobytesPerSecond == 0 }
  var active: Bool { !finished && !waiting && !paused }

  var status: LocalizedStringKey {
    if finished { return "Import Complete" }
    if waiting { return "Waiting for Camera" }
    if paused { return "Paused" }
    return "Importing"
  }

  var symbol: String {
    if finished { return "checkmark.circle.fill" }
    if waiting { return "clock.fill" }
    if paused { return "pause.circle.fill" }
    return "camera.fill"
  }

  var tint: Color { finished ? .green : active ? .blue : .orange }
}

private struct CameraLabel: View {
  let transfer: Delivery

  var body: some View {
    Label {
      Text(transfer.camera).lineLimit(1).truncationMode(.middle)
    } icon: {
      Image(systemName: transfer.symbol).foregroundStyle(transfer.tint)
    }
    .font(.headline)
  }
}

private struct StatusLabel: View {
  let transfer: Delivery

  var body: some View {
    Text(transfer.status)
      .font(.subheadline.weight(.medium))
      .foregroundStyle(transfer.active ? Color.secondary : transfer.tint)
      .multilineTextAlignment(.trailing)
      .fixedSize(horizontal: false, vertical: true)
  }
}

private struct DeliveryHeader: View {
  let transfer: Delivery

  var body: some View {
    HStack {
      CameraLabel(transfer: transfer)
      Spacer(minLength: 6)
      StatusLabel(transfer: transfer).layoutPriority(1)
    }
    .accessibilityElement(children: .combine)
  }
}

private struct DeliveryProgress: View {
  let transfer: Delivery

  var body: some View {
    VStack(spacing: 7) {
      if !transfer.finished {
        Meter(title: "Photo", fraction: transfer.photo, tint: transfer.tint) {
          Text(transfer.photo, format: .percent.precision(.fractionLength(0)))
        }
      }
      Meter(title: "Queue", fraction: transfer.batch, tint: transfer.active ? .teal : transfer.tint) {
        Text("\(transfer.completed) of \(transfer.total)")
      }
      if !transfer.finished && !transfer.waiting {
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
