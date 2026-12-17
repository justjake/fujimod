import SwiftUI

/// The PNGs are cropped to their drawing bounds at build time. Keep the
/// illustration beside the entire label, including a wrapped status.
struct CameraHeading<Content: View>: View {
  let model: String?
  let width: CGFloat
  @ViewBuilder let content: () -> Content

  var body: some View {
    HStack(alignment: .center, spacing: 12) {
      VStack(alignment: .leading, spacing: 4, content: content)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
      if let name = model, ["X70", "X100T"].contains(name),
        let art = UIImage(named: name)
      {
        Image(uiImage: art).renderingMode(.original).resizable().scaledToFit()
          .frame(maxWidth: width, maxHeight: width * 0.58)
          .accessibilityHidden(true)
      }
    }
  }
}
