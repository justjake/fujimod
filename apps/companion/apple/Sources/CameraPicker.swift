import CompanionTypes
import SwiftUI

struct CameraToolbar: ToolbarContent {
  var body: some ToolbarContent {
    #if os(iOS)
      ToolbarItem(placement: .topBarLeading) { CameraPicker() }
    #else
      ToolbarItem(placement: .navigation) { CameraPicker() }
    #endif
  }
}

struct CameraPicker: View {
  @EnvironmentObject private var session: Session

  var body: some View {
    let connection = session.view.connection
    // Studio selects sample bodies by name. Paired cameras have stable profile IDs.
    let sample = session.view.selected
    let name = sample ?? connection.displayName
    let selection = Binding(
      get: { sample ?? connection.camera ?? "" },
      set: { id in
        if sample != nil {
          session.send(.selectCamera(id))
        } else {
          session.connect(.inspectCamera(id))
        }
      })

    Menu {
      Picker("Camera", selection: selection) {
        if sample != nil {
          ForEach(session.view.cameras, id: \.self) { Text(verbatim: $0).tag($0) }
        } else {
          ForEach(connection.cameras, id: \.id) { camera in
            Text(verbatim: camera.name).tag(camera.id)
          }
        }
      }
      #if os(iOS)
        if sample == nil {
          Divider()
          Button("Add Camera", systemImage: "plus") {
            session.connect(.addCamera(UUID().uuidString))
          }
        }
      #endif
    } label: {
      HStack(spacing: 5) {
        Image(systemName: "camera").accessibilityHidden(true)
        Text(verbatim: String(name.trimmingPrefix("FUJIFILM-")))
          .fontWeight(.semibold).lineLimit(1).truncationMode(.middle)
          .frame(maxWidth: 120).fixedSize(horizontal: true, vertical: false)
        Image(systemName: "chevron.down").font(.caption2.bold())
      }
    }
    .menuIndicator(.hidden)
    .foregroundStyle(.primary)
    .disabled(sample == nil && !connection.canSelectCamera)
    .accessibilityLabel("Camera")
    .accessibilityValue(name)
  }
}
