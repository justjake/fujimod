import CompanionTypes
import SwiftUI

struct PCImportPanel: View {
  @EnvironmentObject private var session: Session
  let destination: String
  let editable: Bool
  var body: some View {
    let v = session.view.connection.delivery
    if let camera = session.view.connection.stockCamera { LabeledContent("Camera", value: camera) }
    LabeledContent("Destination", value: destination)
    LabeledContent("Camera IP") {
      if editable {
        TextField("Camera IP", text: Binding(get: { v.address }, set: { session.connect(.editAddress($0)) }), prompt: Text(v.peer ?? "Automatic").foregroundStyle(.secondary))
          .keyboardType(.decimalPad).autocorrectionDisabled()
          .multilineTextAlignment(.trailing).monospacedDigit()
      } else { Text(v.address.isEmpty ? (v.peer ?? "Automatic") : v.address).monospacedDigit() }
    }
  }
}

struct PCProgress: View {
  @EnvironmentObject private var session: Session
  let progress: Double
  var body: some View {
    if let pc = session.view.connection.pcPhoto, pc.size > 0 {
      VStack(spacing: 8) {
        LabeledContent(pc.status == "Last photo" ? "Last photo" : "Current photo") {
          Text("\((pc.kilobytesPerSecond ?? 0).formatted()) KB/s").fontWeight(.semibold)
        }
        ProgressView(value: pc.photoProgress)
        LabeledContent("Received", value: String(format: "%.2f / %.2f MB", Double(pc.received)/1e6, Double(pc.size)/1e6))
          .font(.footnote).foregroundStyle(.secondary)
        if progress > 0 && progress < 1 {
          LabeledContent("Batch", value: progress.formatted(.percent))
          ProgressView(value: progress).tint(.green)
        }
      }.monospacedDigit()
    }
  }
}
