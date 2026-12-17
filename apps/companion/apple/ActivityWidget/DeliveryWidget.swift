import ActivityKit
import SwiftUI
import WidgetKit

@main
struct DeliveryWidget: Widget {
  var body: some WidgetConfiguration {
    ActivityConfiguration(for: DeliveryActivity.self) { context in
      let transfer = Delivery(context)
      DeliveryPanel(transfer: transfer)
        .widgetURL(transfer.phase.tapURL)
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
      .widgetURL(transfer.phase.tapURL)
      .keylineTint(transfer.tint)
    }
  }
}

private extension Delivery {
  init(_ context: ActivityViewContext<DeliveryActivity>) {
    self.init(camera: context.attributes.camera, state: context.state, stale: context.isStale)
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
