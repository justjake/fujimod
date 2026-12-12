import MapKit
import Photos
import SwiftUI

struct Thumbnail: View {
  let url: URL
  var fit = false
  @State private var image: PlatformImage?
  var body: some View {
    Color(white: fit ? 0 : 0.08).overlay {
      if let image {
        Image(platform: image).resizable().aspectRatio(contentMode: fit ? .fit : .fill)
      } else {
        Image(systemName: "photo").foregroundStyle(.tertiary)
      }
    }.clipped().contentShape(Rectangle())
      .task(id: url) {
        let url = url
        let result = await Task.detached(priority: .userInitiated) {
          PlatformImage(contentsOfFile: url.path)
        }.value
        if !Task.isCancelled { image = result }
      }
  }
}

struct PhotosGrid: View {
  @EnvironmentObject private var session: Session
  private var view: AppView { session.view }
  private var columns: [GridItem] { [GridItem(.adaptive(minimum: 107, maximum: 178), spacing: 2)] }
  var body: some View {
    VStack(spacing: 0) {
      Picker(
        "Source",
        selection: Binding(
          get: { view.imported ? "imported" : "onCamera" }, set: { session.invoke($0) })
      ) {
        ForEach(view.sources) { control in Text(control.title).tag(control.id) }
      }.pickerStyle(.segmented).frame(maxWidth: 420).padding(.horizontal, 18).padding(.vertical, 12)
      if view.imported {
        history
      } else if let gallery = view.receiver.gallery {
        cameraGrid(gallery)
      } else if let progress = view.progress {
        Spacer()
        ProgressView(value: progress).frame(maxWidth: 250)
        Text(view.status).font(.headline).padding()
        Spacer()
      } else {
        ContentUnavailableView {
          Label(view.waiting, systemImage: "camera")
        } description: {
          if let message = view.issue ?? view.hint { Text(message) }
        } actions: {
          if let action = view.offer {
            CommandButton(action).labelStyle(.titleOnly).buttonStyle(.borderedProminent).tint(.blue)
          }
        }
      }
    }.background(.black).navigationTitle("Photos")
  }

  @ViewBuilder private var history: some View {
    if view.history.isEmpty {
      ContentUnavailableView("No imports", systemImage: "photo.stack")
    } else {
      ScrollView {
        LazyVGrid(columns: columns, spacing: 2) {
          ForEach(view.history) { receipt in
            Button {
              session.invoke("open", id: receipt.id)
            } label: {
              Thumbnail(url: Library.thumbnail(receipt.id)).aspectRatio(1, contentMode: .fit)
                .overlay(alignment: .bottomTrailing) {
                  if receipt.tagged {
                    Image(systemName: "location.fill").font(.caption.bold()).shadow(radius: 3)
                      .padding(8)
                  }
                }
            }.buttonStyle(.plain).accessibilityLabel(receipt.item.photo.filename)
          }
        }
      }
    }
  }

  private func cameraGrid(_ gallery: Status.Gallery) -> some View {
    VStack(spacing: 10) {
      HStack {
        Text(view.receiver.camera).font(.subheadline).foregroundStyle(.secondary)
        Spacer()
        if let done = view.galleryControls.first { CommandButton(done).labelStyle(.titleOnly) }
      }.padding(.horizontal)
      if gallery.loading { ProgressView().controlSize(.small) }
      ScrollView {
        LazyVGrid(columns: columns, spacing: 2) {
          ForEach(gallery.items) { item in
            let chosen = gallery.selected[String(item.handle)] != nil
            Button {
              session.invoke("toggle", handle: item.handle)
            } label: {
              Thumbnail(
                url: item.saved
                  ? Library.thumbnail(item.id)
                  : Library.folder.appending(path: item.id + ".preview")
              )
              .aspectRatio(1, contentMode: .fit)
              .overlay(alignment: .bottomLeading) {
                if !item.preview && !item.saved {
                  Text(item.photo.filename).font(.caption2).lineLimit(1).padding(6)
                }
              }.overlay(alignment: .topTrailing) {
                Image(
                  systemName: item.saved
                    ? "checkmark.icloud.fill" : chosen ? "checkmark.circle.fill" : "circle"
                )
                .font(.title3).symbolRenderingMode(.palette)
                .foregroundStyle(.white, chosen ? Color.blue : Color.black.opacity(0.55)).shadow(
                  radius: 2
                ).padding(7)
              }
            }.buttonStyle(.plain).disabled(item.saved || gallery.loading)
              .accessibilityLabel(item.photo.filename)
              .accessibilityValue(item.saved ? "Imported" : chosen ? "Selected" : "Not selected")
          }
        }.id(gallery.page)
      }
      if !view.page.isEmpty {
        HStack {
          ForEach(view.galleryControls.dropFirst().dropLast()) { control in
            CommandButton(control).labelStyle(.iconOnly)
            if control.action == "previous" {
              Spacer()
              Text(view.page).monospacedDigit()
              Spacer()
            }
          }
        }.padding(.horizontal, 24)
      }
      if let download = view.galleryControls.last {
        CommandButton(download).buttonStyle(.borderedProminent).controlSize(.large).tint(.blue)
      }
    }.padding(.bottom, 8)
  }
}

struct PhotoDetail: View {
  @EnvironmentObject private var session: Session
  let receipt: Receipt
  let detail: Detail
  @ObservedObject var assets: PhotoAdapter
  @State private var position: MapCameraPosition = .automatic
  @State private var zoom = 1.0
  @GestureState private var magnification = 1.0

  var body: some View {
    VStack(spacing: 0) {
      Group {
        if let image = assets.image {
          Image(platform: image).resizable().scaledToFit()
        } else {
          Thumbnail(url: Library.thumbnail(receipt.id), fit: true)
        }
      }.scaleEffect(max(1, zoom * magnification)).frame(maxWidth: .infinity, maxHeight: .infinity)
        .clipped().contentShape(Rectangle())
        .gesture(
          MagnifyGesture().updating($magnification) { value, state, _ in state = value.magnification
          }
          .onEnded { zoom = min(5, max(1, zoom * $0.magnification)) }
        )
        .onTapGesture(count: 2) { withAnimation(.snappy) { zoom = zoom > 1 ? 1 : 2 } }
      if detail.loading { ProgressView().padding() }
      if let issue = detail.issue { Text(issue).font(.footnote).foregroundStyle(.orange).padding() }
      if detail.info {
        Grid(alignment: .leading, horizontalSpacing: 24, verticalSpacing: 8) {
          GridRow {
            Text("Camera").foregroundStyle(.secondary)
            Text(receipt.item.camera)
          }
          if let date = receipt.item.photo.time {
            GridRow {
              Text("Captured").foregroundStyle(.secondary)
              Text(date.formatted())
            }
          }
          GridRow {
            Text("Saved").foregroundStyle(.secondary)
            Text(receipt.saved.formatted())
          }
          GridRow {
            Text("Size").foregroundStyle(.secondary)
            Text(Int64(receipt.item.photo.size), format: .byteCount(style: .file))
          }
          GridRow {
            Text("Geotag at import").foregroundStyle(.secondary)
            Text(receipt.tagged ? "Added" : "None")
          }
        }.font(.subheadline).padding(18).panel().padding()
      }
      HStack(spacing: 24) {
        if assets.image == nil, let full = detail.fullSize { CommandButton(full) }
        if let edit = detail.edit { CommandButton(edit) }
      }.padding(.vertical, 12)
    }.background(.black).navigationTitle(receipt.item.photo.filename)
      #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar(.hidden, for: .tabBar)
      #endif
      .toolbar {
        Button("Info", systemImage: detail.info ? "info.circle.fill" : "info.circle") {
          session.invoke("info")
        }
      }
      .sheet(
        isPresented: Binding(
          get: { detail.editing }, set: { if !$0 { session.invoke(detail.cancel.action) } })
      ) {
        NavigationStack {
          Map(position: $position).onMapCameraChange {
            session.send(
              .init(
                event: "center", latitude: $0.region.center.latitude,
                longitude: $0.region.center.longitude))
          }.overlay {
            Image(systemName: "plus.circle.fill").font(.title).foregroundStyle(.blue, .white)
              .allowsHitTesting(false)
          }.navigationTitle("Photo location")
            .toolbar {
              ToolbarItem(placement: .cancellationAction) { CommandButton(detail.cancel) }
              ToolbarItem(placement: .confirmationAction) { CommandButton(detail.save) }
              if let remove = detail.remove { ToolbarItem { CommandButton(remove) } }
            }
        }
        .frame(minWidth: 300, minHeight: 320)
        .onAppear {
          if let location = assets.asset?.location {
            position = .region(
              .init(center: location.coordinate, latitudinalMeters: 1500, longitudinalMeters: 1500))
          }
        }
      }
  }
}
