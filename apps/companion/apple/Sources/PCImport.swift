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
