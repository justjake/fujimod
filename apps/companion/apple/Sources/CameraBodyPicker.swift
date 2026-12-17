#if os(iOS)
import CompanionTypes
import SwiftUI

struct CameraArtwork: View {
  let asset: String?

  var body: some View {
    if let asset, let image = UIImage(named: asset) {
      Image(uiImage: image).renderingMode(.original).resizable().scaledToFit()
    } else {
      Image(systemName: "camera.fill")
        .resizable().scaledToFit().symbolRenderingMode(.hierarchical)
        .foregroundStyle(.secondary).padding(.vertical, 6)
    }
  }
}

struct CameraBodyPicker: View {
  @EnvironmentObject private var session: Session
  @Environment(\.dismiss) private var dismiss
  @State private var query = ""
  @ScaledMetric(relativeTo: .body) private var artWidth = 86.0

  var body: some View {
    let view = session.view.connection
    let manual = view.book?.directory.entries.first(where: { $0.id == view.camera })?.manual == true
    NavigationStack {
      List {
        if query.isEmpty {
          Section {
            Button {
              choose(nil)
            } label: {
              HStack(spacing: 14) {
                Image(systemName: "camera.viewfinder")
                  .font(.title2).foregroundStyle(.secondary)
                  .frame(width: min(artWidth, 98))
                Text("Automatic")
                Spacer()
                if !manual { checkmark }
              }
              .padding(.vertical, 4).contentShape(Rectangle())
            }.buttonStyle(.plain)
          }
        }
        Section {
          ForEach(view.bodies, id: \.asset) { model in
            let selected = manual && model.asset == view.illustration
            Button { choose(model.asset) } label: {
              HStack(spacing: 14) {
                CameraArtwork(asset: model.asset)
                  .frame(width: min(artWidth, 98), height: 64)
                  .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                  Text(model.title).font(.headline)
                  Group {
                    Text(model.generation)
                    if !model.wireless.isEmpty { Text(model.wireless) }
                  }.font(.footnote).foregroundStyle(.secondary)
                }.fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if selected { checkmark }
              }
              .padding(.vertical, 6).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("Body-" + model.asset)
            .accessibilityAddTraits(selected ? .isSelected : [])
          }
        }
      }
      .contentMargins(.top, 12, for: .scrollContent)
      .listSectionSpacing(14)
      .overlay {
        if !query.isEmpty && view.bodies.isEmpty {
          ContentUnavailableView.search(text: query)
        }
      }
      .navigationTitle("Camera Body")
      .navigationBarTitleDisplayMode(.inline)
      .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search cameras")
      .onChange(of: query) { _, text in session.connect(.searchBodies(text)) }
      .scrollDismissesKeyboard(.immediately)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) {
          Button("Cancel") { dismiss() }
        }
      }
    }
  }

  private var checkmark: some View {
    Image(systemName: "checkmark").fontWeight(.semibold).foregroundStyle(.tint)
  }

  private func choose(_ asset: String?) {
    session.connect(.chooseBody(asset))
    dismiss()
  }
}
#endif
