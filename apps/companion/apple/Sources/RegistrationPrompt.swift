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
