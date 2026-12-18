import CompanionTypes
import SwiftUI

extension View {
  func cameraRegistration(_ session: Session) -> some View {
    let request = session.view.connection.registration
    return alert(
      "Allow this camera to send photos?",
      isPresented: Binding(get: { request != nil }, set: { _ in }),
      presenting: request
    ) { camera in
      Button("Allow") { session.connect(.decideRegistration(id: camera.id, allow: true)) }
      Button("Don’t Allow", role: .cancel) {
        session.connect(.decideRegistration(id: camera.id, allow: false))
      }
    } message: { camera in
      Text(verbatim: camera.camera + " · " + camera.address)
    }
  }
}

struct ReceiverPicker: View {
  var showsName = false
  @EnvironmentObject private var session: Session
  var body: some View {
    let view = session.view.connection
    Menu {
      Picker(
        "Camera",
        selection: Binding(
          get: { view.camera ?? "" }, set: { session.connect(.inspectCamera($0)) })
      ) {
        ForEach(view.cameras, id: \.id) { camera in
          Text(verbatim: camera.name).tag(camera.id)
        }
      }
      #if os(iOS)
        Divider()
        Button("Add Camera", systemImage: "plus") {
          session.connect(.addCamera(UUID().uuidString))
        }
      #endif
    } label: {
      HStack(spacing: 5) {
        if showsName {
          Text(verbatim: String(view.displayName.trimmingPrefix("FUJIFILM-")))
            .fontWeight(.semibold).lineLimit(1).truncationMode(.middle)
            .frame(maxWidth: 120).fixedSize(horizontal: true, vertical: false)
        } else {
          Image(systemName: "camera")
        }
        Image(systemName: "chevron.down").font(.caption2.bold())
      }
    }
    .menuIndicator(.hidden)
    .disabled(!view.canSelectCamera)
    .accessibilityLabel("Camera")
    .accessibilityValue(view.displayName)
  }
}
