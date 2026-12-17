import CompanionTypes
import SwiftUI

struct PCImportPanel: View {
  @EnvironmentObject private var session: Session
  let destination: String
  let camera: ReceiverCamera?
  @State private var address = ""
  @State private var editing = false

  var body: some View {
    let v = session.view.connection
    let peer = v.delivery.peer ?? "Automatic"
    LabeledContent("Destination Name", value: destination)
    Button {
      address = v.delivery.address
      editing = true
    } label: {
      LabeledContent("Camera IP") {
        Text(v.delivery.address.isEmpty ? peer : v.delivery.address)
          .monospacedDigit().foregroundStyle(.tint)
      }
    }
    .disabled(!v.canEditAddress)
    .alert("Camera IP", isPresented: $editing) {
      TextField(peer, text: $address)
        .keyboardType(.numbersAndPunctuation).autocorrectionDisabled()
      Button("Automatic") { session.connect(.editAddress("")) }
      Button("Save") { session.connect(.editAddress(address)) }
      Button("Cancel", role: .cancel) {}
    }
    LabeledContent("Camera Name", value: camera?.name ?? "Not registered")
  }
}
