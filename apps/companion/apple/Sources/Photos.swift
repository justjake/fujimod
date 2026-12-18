import CompanionTypes
import SwiftUI
import Photos

struct Review: View {
  @EnvironmentObject var session: Session
  var body: some View {
    let v = session.view.connection
    Group {
      if v.galleryCount > 0 {
        CameraReview()
      } else {
        ScrollView {
          ContentUnavailableView {
            if v.reviewing { ProgressView() }
            Label(v.reviewTitle, systemImage: "photo.on.rectangle")
          } description: {
            if let detail = v.reviewDetail { Text(detail) }
          } actions: {
            if case .start = v.action {
              Button(v.primary) { session.connect(v.action) }.buttonStyle(.borderedProminent)
            }
          }
          .padding(.top, 80)
        }
        .toolbar {
          ToolbarItem { ReviewHistoryButton() }
        }
      }
    }
    .background(.black)
    .toolbar { CameraToolbar() }
    .navigationDestination(
      isPresented: Binding(
        get: { session.view.history != nil }, set: { if !$0 { session.send(.back) } })
    ) {
      ImportHistory()
    }
  }
}

struct ReviewHistoryButton: View {
  @EnvironmentObject var session: Session
  var body: some View {
    Button("Import History", systemImage: "clock.arrow.circlepath") { session.send(.history) }
  }
}

private struct ImportHistory: View {
  @EnvironmentObject var session: Session
  @State private var olderPages: [ImportRun] = []
  private var runs: [ImportRun] {
    let current = session.view.connection.history
    let ids = Set(current.map(\.id))
    return olderPages.filter { !ids.contains($0.id) } + current
  }

  var body: some View {
    let groups = runs
    let page = session.view.history ?? 0
    ScrollView {
      LazyVStack(alignment: .leading, spacing: 22) {
        ForEach(groups, id: \.id) { run in
          VStack(alignment: .leading, spacing: 9) {
            HStack(alignment: .lastTextBaseline) {
              VStack(alignment: .leading, spacing: 3) {
                if run.started > 0 {
                  let date = Date(timeIntervalSince1970: run.started)
                  Text(date.formatted(.dateTime.month(.wide).day().year()))
                    .font(.title3.bold())
                  Text("\(run.camera) · \(date.formatted(date: .omitted, time: .shortened))")
                    .font(.subheadline).foregroundStyle(.secondary)
                } else {
                  Text("Earlier Imports").font(.title3.bold())
                }
              }
              Spacer()
              Text(run.total == 1 ? "1 photo" : "\(run.total) photos")
                .font(.subheadline).foregroundStyle(.secondary)
            }.padding(.horizontal)
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 108), spacing: 2)], spacing: 2) {
              ForEach(run.rows, id: \.key) { row in
                Button { session.send(.inspect(.open(row.key))) } label: {
                  Thumbnail(key: row.key, name: row.filename)
                }.buttonStyle(.plain).accessibilityLabel(row.filename)
              }
            }
          }
        }
        if session.view.connection.moreHistory {
          ProgressView().frame(maxWidth: .infinity).task(id: page) {
            guard session.view.history == page else { return }
            olderPages = groups
            session.send(.historyPage(page + 1))
          }
        }
      }.padding(.vertical)
    }
    .overlay {
      if groups.isEmpty { ContentUnavailableView("No Imports", systemImage: "photo") }
    }
    .navigationTitle("Import History")
    .navigationDestination(
      isPresented: Binding(
        get: { session.view.inspector.key != nil },
        set: { if !$0 { session.send(.inspect(.close)) } }
      )
    ) {
      if let row = groups.lazy.flatMap(\.rows).first(where: { $0.key == session.view.inspector.key }) {
        PhotoDetail(row: row, assets: session.assets)
      }
    }
  }
}

// The alert belongs to the app, since a Sync import can finish on any tab.
struct ImportConfirmation: ViewModifier {
  @EnvironmentObject var session: Session
  @Environment(\.scenePhase) private var phase
  @State private var prompt: CleanupPrompt?
  @State private var unavailable = false

  func body(content: Content) -> some View {
    content
      .onChange(of: session.view.cleanup, initial: true) { _, pending in
        prompt = pending
      }
      .onChange(of: phase) { _, current in
        if current == .background, let pending = session.view.cleanup {
          session.send(.cleanup(pending.id, false))
        }
      }
      .alert(title, isPresented: Binding(get: { prompt != nil }, set: { if !$0 { prompt = nil } }),
             presenting: prompt) { pending in
        Button("Keep Originals", role: .cancel) { session.send(.cleanup(pending.id, false)) }
        Button("Delete from \(pending.camera)", role: .destructive) {
          Task { await confirm(pending) }
        }
      } message: { _ in
        Text("Delete the imported JPEGs from the SD card? RAW files will be kept.")
      }
      .alert("Originals Kept", isPresented: $unavailable) {
        Button("OK", role: .cancel) {}
      } message: {
        Text("Couldn’t verify every imported photo in Photos.")
      }
      .alert("Import Complete", isPresented: Binding(
        get: { session.view.cleanupResult != nil },
        set: { if !$0 { session.send(.dismissCleanup) } })
      ) {
        Button("OK", role: .cancel) {}
      } message: { Text(session.view.cleanupResult ?? "") }
  }

  private var title: String {
    let count = prompt?.assets.count ?? 0
    return count == 1 ? "1 Photo Imported" : "\(count) Photos Imported"
  }

  @MainActor private func confirm(_ pending: CleanupPrompt) async {
    let access = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
    guard session.view.cleanup?.id == pending.id else { return }
    let verified = (access == .authorized || access == .limited)
      && !pending.assets.isEmpty
      && PHAsset.fetchAssets(withLocalIdentifiers: pending.assets, options: nil).count == pending.assets.count
    session.send(.cleanup(pending.id, verified))
    unavailable = !verified
  }
}

private struct Thumbnail: View {
  let key: String
  let name: String
  var full = false
  var body: some View {
    let url = Library.thumbnail(key)
    Color.white.opacity(0.08).aspectRatio(full ? 0.8 : 1, contentMode: .fit)
      .overlay {
        AsyncImage(url: url) { image in
          image.resizable().aspectRatio(contentMode: full ? .fit : .fill)
        } placeholder: {
          Image(systemName: "photo").foregroundStyle(.secondary)
        }
      }.clipped()

  }
}

private struct PhotoDetail: View {
  @EnvironmentObject var session: Session
  let row: ImportRow
  @ObservedObject var assets: PhotoAdapter
  @State private var latitude = ""
  @State private var longitude = ""

  var body: some View {
    let info = session.view.inspector
    ScrollView {
      if let image = assets.image {
        Image(platform: image).resizable().scaledToFit()
      } else {
        Thumbnail(key: row.key, name: row.filename, full: true)
      }
      VStack(alignment: .leading, spacing: 12) {
        Text(row.camera).font(.title3.bold())
        Text(row.captureDate)
        ForEach(row.metadata, id: \.self) { Text($0) }
        if let error = info.issue { Text(error).foregroundStyle(.orange) }
        if info.busy {
          ProgressView()
        } else if info.asset != nil && assets.image == nil {
          Button("Open Original") { session.send(.inspect(.load)) }
        }
        if info.editable && !info.busy {
          HStack {
            TextField("Latitude", text: $latitude)
            TextField("Longitude", text: $longitude)
          }.textFieldStyle(.roundedBorder)
          if let lat = Double(latitude), let lon = Double(longitude) {
            Button("Set Location") {
              session.send(.inspect(.set(Coordinates(latitude: lat, longitude: lon))))
            }
          }
          if info.located {
            Button("Remove Location", role: .destructive) { session.send(.inspect(.remove)) }
          }
        }
      }.monospacedDigit().padding()
    }.navigationTitle(row.filename)
  }
}
