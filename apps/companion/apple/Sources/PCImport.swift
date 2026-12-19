import CompanionTypes
import SwiftUI

struct PCImportPanel: View {
  @EnvironmentObject private var session: Session
  let camera: ReceiverCamera?

  var body: some View {
    let v = session.view.connection
    ImportField(title: "Destination Name", value: v.customDestination ?? "",
                placeholder: v.automaticDestination, keyboard: .asciiCapable) { name in
      session.connect(.editDestination(name.isEmpty ? nil : name))
    }
    .disabled(!v.canReconfigure || v.reviewing)

    ImportField(title: "Camera IP", value: v.delivery.address,
                placeholder: v.delivery.peer.map { "Automatic · " + $0 } ?? "Automatic",
                keyboard: .numbersAndPunctuation) { address in
      guard session.view.connection.camera == v.camera else { return }
      session.connect(.editAddress(address))
    }
    .id(v.camera)
    .disabled(!v.canReconfigure || v.reviewing)

    LabeledContent("Camera Name", value: camera?.name ?? "Not registered")
  }
}

// Changing a receiver setting may restart its listener. Keep edits local until blur.
private struct ImportField: View {
  let title: String
  let value: String
  let placeholder: String
  let keyboard: UIKeyboardType
  let save: (String) -> Void
  @State private var draft: String?
  @FocusState private var focused: Bool

  var body: some View {
    HStack {
      Text(title).layoutPriority(1).accessibilityHidden(true)
      TextField(title, text: Binding(get: { draft ?? value }, set: { draft = $0 }),
                prompt: Text(verbatim: placeholder))
        .accessibilityLabel(title)
        .multilineTextAlignment(.trailing)
        .keyboardType(keyboard)
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        .focused($focused)
        .submitLabel(.done)
        .onSubmit { focused = false }
        .onChange(of: focused) { _, editing in
          if !editing { commit() }
        }
        .onDisappear { commit() }
    }
    .contentShape(Rectangle())
    .onTapGesture { focused = true }
  }

  private func commit() {
    guard let text = draft?.trimmingCharacters(in: .whitespacesAndNewlines) else { return }
    draft = nil
    if text != value { save(text) }
  }
}
