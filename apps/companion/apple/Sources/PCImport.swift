import CompanionTypes
import SwiftUI

struct PCImportPanel: View {
  @EnvironmentObject private var session: Session
  let camera: ReceiverCamera?
  @State private var destination = ""
  @State private var editingDestination = false
  @State private var address = ""
  @State private var editing = false

  var body: some View {
    let v = session.view.connection
    let peer = v.delivery.peer ?? "Automatic"
    Button {
      destination = v.destination
      editingDestination = true
    } label: {
      LabeledContent("Destination Name") {
        Text(verbatim: v.destination).foregroundStyle(.tint)
      }
    }
    .accessibilityLabel("Destination Name")
    .accessibilityValue(v.destination)
    .disabled(!v.canReconfigure || v.reviewing)
    .alert("Destination Name", isPresented: $editingDestination) {
      TextField(v.automaticDestination, text: $destination)
        .keyboardType(.asciiCapable).textInputAutocapitalization(.never).autocorrectionDisabled()
      Button("Save") { session.connect(.editDestination(destination)) }
      if v.customDestination != nil {
        Button("Use Default Name") { session.connect(.editDestination(nil)) }
      }
      Button("Cancel", role: .cancel) {}
    }
    Button {
      address = v.delivery.address
      editing = true
    } label: {
      LabeledContent("Camera IP") {
        Text(v.delivery.address.isEmpty ? peer : v.delivery.address)
          .monospacedDigit().foregroundStyle(.tint)
      }
    }
    .disabled(!v.canReconfigure)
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
