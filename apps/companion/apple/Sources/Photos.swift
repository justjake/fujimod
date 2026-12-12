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
  #if os(iOS)
    @Environment(\.horizontalSizeClass) private var width
  #endif
  private var columns: [GridItem] {
    #if os(iOS)
      if width == .compact { return Array(repeating: GridItem(.flexible(), spacing: 2), count: 3) }
    #endif
    return [GridItem(.adaptive(minimum: 170, maximum: 235), spacing: 2)]
  }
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
              .accessibilityIdentifier("importedPhoto")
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
            let chosen = item.selected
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
            }.buttonStyle(.plain).disabled(!item.enabled)
              .accessibilityLabel(item.photo.filename)
              .accessibilityValue(item.accessibility)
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
  var body: some View {
    VStack(spacing: 0) {
      ViewerImage(receipt: receipt, detail: detail, assets: assets).id(receipt.id)
        .overlay(alignment: .bottomTrailing) {
          if detail.loading { ProgressView().padding(16) }
        }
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
      Filmstrip(detail: detail)
      HStack(spacing: 16) {
        CommandButton(detail.previous).labelStyle(.iconOnly).frame(width: 44, height: 44)
          .keyboardShortcut(.leftArrow, modifiers: [])
        Spacer(minLength: 0)
        Text(detail.position).accessibilityIdentifier("photoPosition").monospacedDigit().font(
          .subheadline
        ).foregroundStyle(.secondary)
        Spacer(minLength: 0)
        CommandButton(detail.next).labelStyle(.iconOnly).frame(width: 44, height: 44)
          .keyboardShortcut(.rightArrow, modifiers: [])
      }.buttonStyle(.plain).padding(.horizontal, 12).frame(maxWidth: 600)
    }.background(.black).navigationTitle(receipt.item.photo.filename)
      #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar(.hidden, for: .tabBar)
      #endif
      .toolbar {
        if let full = detail.fullSize { CommandButton(full).labelStyle(.iconOnly) }
        if let edit = detail.edit { CommandButton(edit).labelStyle(.iconOnly) }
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

private struct Filmstrip: View {
  @EnvironmentObject private var session: Session
  let detail: Detail
  var body: some View {
    ScrollViewReader { proxy in
      ScrollView(.horizontal) {
        LazyHStack(spacing: 3) {
          ForEach(session.view.history) { item in
            let selected = item.id == detail.id
            Button {
              session.invoke("open", id: item.id)
            } label: {
              Thumbnail(url: Library.thumbnail(item.id))
                .frame(width: selected ? 58 : 42, height: 46)
                .clipShape(.rect(cornerRadius: 5))
                .overlay {
                  if selected {
                    RoundedRectangle(cornerRadius: 5).strokeBorder(.white, lineWidth: 2)
                  }
                }.opacity(selected ? 1 : 0.72)
            }.buttonStyle(.plain).id(item.id)
              .accessibilityLabel(item.item.photo.filename).accessibilityIdentifier(
                "filmstripPhoto"
              )
              .accessibilityAddTraits(selected ? .isSelected : [])
          }
        }.padding(.horizontal, 12)
      }.scrollIndicators(.hidden).frame(height: 56)
        .onChange(of: detail.id, initial: true) { _, id in
          proxy.scrollTo(id, anchor: .center)
        }
    }
  }
}

private struct ViewerImage: View {
  @EnvironmentObject private var session: Session
  let receipt: Receipt
  let detail: Detail
  @ObservedObject var assets: PhotoAdapter
  @State private var zoom: CGFloat = 1
  @State private var offset = CGSize.zero
  @GestureState private var drag = CGSize.zero
  @GestureState private var scale: CGFloat = 1
  @State private var preview: PlatformImage?

  var body: some View {
    GeometryReader { proxy in
      let size = proxy.size
      let image = assets.image ?? preview
      let bounds = image?.size ?? size
      let factor = min(size.width / max(1, bounds.width), size.height / max(1, bounds.height))
      let fitted = CGSize(width: bounds.width * factor, height: bounds.height * factor)
      let magnification = min(6, max(1, zoom * scale))
      ZStack {
        Color.black
        if let image {
          Image(platform: image).resizable().scaledToFit()
            .scaleEffect(magnification)
            .offset(clamp(translation: drag, scale: magnification, photo: fitted, canvas: size))
            .accessibilityLabel(receipt.item.photo.filename)
        }
      }.frame(width: size.width, height: size.height).clipped().contentShape(Rectangle())
        .onTapGesture(count: 2) { point in
          withAnimation(.snappy) {
            if zoom > 1 {
              zoom = 1
              offset = .zero
            } else {
              zoom = 2
              let translation = CGSize(
                width: (size.width / 2 - point.x) * 2, height: (size.height / 2 - point.y) * 2)
              offset = clamp(translation: translation, scale: 2, photo: fitted, canvas: size)
            }
          }
        }
        .gesture(
          MagnifyGesture().updating($scale) { value, state, _ in state = value.magnification }
            .onEnded { value in
              zoom = min(6, max(1, zoom * value.magnification))
              offset = clamp(translation: .zero, scale: zoom, photo: fitted, canvas: size)
            }
        )
        .simultaneousGesture(
          DragGesture().updating($drag) { value, state, _ in state = value.translation }
            .onEnded { value in
              if zoom > 1 {
                offset = clamp(
                  translation: value.translation, scale: zoom, photo: fitted, canvas: size)
              } else if abs(value.translation.width) > abs(value.translation.height),
                abs(value.predictedEndTranslation.width) > size.width / 4
              {
                let control = value.translation.width < 0 ? detail.next : detail.previous
                if control.enabled { session.invoke(control.action) }
              }
            })
    }.task(id: receipt.id) {
      let url = Library.thumbnail(receipt.id)
      preview = await Task.detached(priority: .userInitiated) {
        PlatformImage(contentsOfFile: url.path)
      }.value
    }
  }
  private func clamp(translation: CGSize, scale: CGFloat, photo: CGSize, canvas: CGSize) -> CGSize {
    let x = max(0, (photo.width * scale - canvas.width) / 2)
    let y = max(0, (photo.height * scale - canvas.height) / 2)
    return CGSize(
      width: min(x, max(-x, offset.width + translation.width)),
      height: min(y, max(-y, offset.height + translation.height)))
  }
}
