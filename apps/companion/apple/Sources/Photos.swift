import CompanionTypes
import SwiftUI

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
    .toolbar {
      #if os(iOS)
        ToolbarItem(placement: .topBarLeading) { ReceiverPicker(showsName: true) }
      #else
        ToolbarItem(placement: .navigation) { ReceiverPicker() }
      #endif
    }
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
  var body: some View {
    let rows = session.view.connection.history
    let page = session.view.history ?? 0
    ScrollView {
      LazyVGrid(columns: [GridItem(.adaptive(minimum: 108), spacing: 2)], spacing: 2) {
        ForEach(rows, id: \.key) { row in
          Button {
            session.send(.inspect(.open(row.key)))
          } label: {
            Thumbnail(key: row.key, name: row.filename)
          }
        }
      }
      if rows.isEmpty { ContentUnavailableView("No imports", systemImage: "photo") }
      HStack {
        if page > 0 { Button("Previous") { session.send(.historyPage(page - 1)) } }
        if session.view.connection.moreHistory {
          Button("Next") { session.send(.historyPage(page + 1)) }
        }
      }
    }.navigationTitle("Import History")
      .navigationDestination(
        isPresented: Binding(
          get: { session.view.inspector.key != nil },
          set: { if !$0 { session.send(.inspect(.close)) } }
        )
      ) {
        if let row = rows.first(where: { $0.key == session.view.inspector.key }) {
          PhotoDetail(row: row, assets: session.assets)
        }
      }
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
      .overlay(alignment: .bottomLeading) {
        if !full {
          Text(name).font(.caption2.monospacedDigit()).foregroundStyle(.white).shadow(radius: 3)
            .padding(5)
        }
      }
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
