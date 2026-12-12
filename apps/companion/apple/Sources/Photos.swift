import ImageIO
import MapKit
import Photos
import SwiftUI

// Decode at the display size on a worker. Only committed thumbnails are immutable.
private actor Previews {
  static let shared = Previews()
  private let cache = NSCache<NSString, PlatformImage>()

  init() {
    cache.totalCostLimit = 48 * 1024 * 1024
  }

  func load(_ url: URL, pixels: Int) -> PlatformImage? {
    guard !Task.isCancelled else { return nil }
    let key = "\(url.path):\(pixels)" as NSString
    if let image = cache.object(forKey: key) { return image }
    let options: [CFString: Any] = [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceCreateThumbnailWithTransform: true,
      kCGImageSourceShouldCacheImmediately: true,
      kCGImageSourceThumbnailMaxPixelSize: pixels,
    ]
    guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
      let cg = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    else { return nil }
    #if os(macOS)
      let image = NSImage(cgImage: cg, size: .zero)
    #else
      let image = UIImage(cgImage: cg)
    #endif
    if url.pathExtension == "jpg" {
      cache.setObject(image, forKey: key, cost: cg.bytesPerRow * cg.height)
    }
    return image
  }
}

struct Thumbnail: View {
  let url: URL
  var pixels = 600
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
        let result = await Previews.shared.load(url, pixels: pixels)
        if !Task.isCancelled { image = result }
      }
  }
}

struct PhotosGrid: View {
  let zoom: Namespace.ID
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
      if view.sources.count > 1 {
        Picker(
          view.sourceLabel,
          selection: Binding(
            get: { view.source }, set: { session.invoke($0) })
        ) {
          ForEach(view.sources) { control in Text(control.title).tag(control.id) }
        }.pickerStyle(.segmented).frame(maxWidth: 420).padding(.horizontal, 18).padding(
          .vertical, 12)
      }
      if view.source == "imported" {
        history
      } else if let gallery = view.receiver.gallery, let controls = view.galleryControls {
        cameraGrid(gallery, controls)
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
    }.background(.black)
  }

  @ViewBuilder private var history: some View {
    if view.history.isEmpty {
      ContentUnavailableView(view.noImports, systemImage: "photo.stack")
    } else {
      ScrollView {
        LazyVGrid(columns: columns, spacing: 2) {
          ForEach(view.history) { receipt in
            Button {
              session.invoke(session.view.open, id: receipt.id)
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
              #if os(iOS)
                .matchedTransitionSource(id: "photos-" + receipt.id, in: zoom)
              #endif
          }
        }
      }
    }
  }

  private func cameraGrid(_ gallery: Status.Gallery, _ controls: AppView.GalleryControls)
    -> some View
  {
    VStack(spacing: 10) {
      HStack {
        Text(view.receiver.camera).font(.subheadline).foregroundStyle(.secondary)
        Spacer()
        CommandButton(controls.done).labelStyle(.titleOnly)
      }.padding(.horizontal)
      if gallery.loading { ProgressView().controlSize(.small) }
      ScrollView {
        LazyVGrid(columns: columns, spacing: 2) {
          ForEach(gallery.items) { item in
            let chosen = item.selected
            Button {
              session.invoke(controls.toggle, handle: item.handle)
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
      if let paging = controls.paging {
        HStack {
          CommandButton(paging.previous)
          Spacer()
          Text(paging.position).monospacedDigit()
          Spacer()
          CommandButton(paging.next)
        }.labelStyle(.iconOnly).padding(.horizontal, 24)
      }
      CommandButton(controls.download).buttonStyle(.borderedProminent).controlSize(.large).tint(
        .blue)
    }.padding(.bottom, 8)
  }
}

private struct PhotoInspector: View {
  let detail: Detail
  @Environment(\.dynamicTypeSize) private var typeSize

  var body: some View {
    ViewThatFits(in: .vertical) {
      rows(compact: false).fixedSize(horizontal: false, vertical: true)
      rows(compact: true).fixedSize(horizontal: false, vertical: true)
      ScrollView { rows(compact: false) }.scrollBounceBehavior(.basedOnSize)
    }
    .clipShape(.rect(cornerRadius: 22)).panel()
    .accessibilityElement(children: .contain).accessibilityIdentifier("photoInspector")
    .id(detail.id)
  }

  private func rows(compact: Bool) -> some View {
    VStack(alignment: .leading, spacing: compact ? 8 : 14) {
      if !detail.exposure.isEmpty {
        ViewThatFits(in: .horizontal) {
          HStack(spacing: 0) {
            ForEach(detail.exposure, id: \.title) { item in
              if item.title != detail.exposure.first?.title {
                Divider().padding(.horizontal, 8)
              }
              VStack(spacing: 4) {
                Text(item.title).font(.caption2).foregroundStyle(.secondary)
                Text(item.value).font(.subheadline.weight(.semibold)).monospacedDigit()
              }.fixedSize().frame(maxWidth: .infinity).accessibilityElement(children: .combine)
            }
          }
          VStack(spacing: 10) {
            ForEach(detail.exposure, id: \.title) { item in
              LabeledContent(item.title, value: item.value).monospacedDigit()
            }
          }
        }
        Divider()
      }
      VStack(spacing: compact ? 4 : 9) {
        ForEach(detail.metadata) { row in
          switch row.value {
          case .text(let value): LabeledContent(row.title, value: value)
          case .cameraTime(let stamp):
            if let date = Capture.date(stamp) {
              LabeledContent(row.title, value: date.formatted())
            }
          case .timestamp(let date): LabeledContent(row.title, value: date.formatted())
          case .bytes(let count):
            LabeledContent(row.title, value: Int64(count), format: .byteCount(style: .file))
          }
        }
      }.font(compact ? .footnote : .subheadline)
    }
    .padding(compact || typeSize.isAccessibilitySize ? 12 : 16)
  }
}

struct PhotoDetail: View {
  @EnvironmentObject private var session: Session
  let receipt: Receipt
  let detail: Detail
  @ObservedObject var assets: PhotoAdapter
  #if os(iOS)
    @Environment(\.verticalSizeClass) private var heightClass
  #endif
  private var compact: Bool {
    #if os(iOS)
      heightClass == .compact
    #else
      false
    #endif
  }

  private var navigation: some View {
    HStack(spacing: compact ? 6 : 16) {
      CommandButton(detail.previous).labelStyle(.iconOnly).frame(width: 44, height: 44)
        .keyboardShortcut(.leftArrow, modifiers: [])
      if !compact { Spacer(minLength: 0) }
      Text(detail.position).accessibilityIdentifier("photoPosition").monospacedDigit()
        .font(.subheadline).foregroundStyle(.secondary).fixedSize()
      if !compact { Spacer(minLength: 0) }
      CommandButton(detail.next).labelStyle(.iconOnly).frame(width: 44, height: 44)
        .keyboardShortcut(.rightArrow, modifiers: [])
    }.buttonStyle(.plain).padding(.horizontal, 12)
  }

  var body: some View {
    VStack(spacing: 0) {
      GeometryReader { proxy in
        let size = proxy.size
        let wide = size.width >= 660 && size.width > size.height * 0.86
        let layout =
          wide ? AnyLayout(HStackLayout(spacing: 0)) : AnyLayout(VStackLayout(spacing: 0))
        layout {
          ViewerImage(receipt: receipt, detail: detail, assets: assets)
            .overlay(alignment: .bottomTrailing) {
              if detail.loading { ProgressView().padding(16) }
            }
          if !detail.metadata.isEmpty && !detail.immersive {
            PhotoInspector(detail: detail)
              .frame(
                maxWidth: wide ? min(366, size.width * 0.4) : 540,
                maxHeight: wide ? nil : min(size.height * 0.49, detail.exposure.isEmpty ? 204 : 322)
              )
              .padding(.horizontal, 16)
              .padding(.vertical, wide && !compact ? 12 : 4)
          }
        }.frame(width: size.width, height: size.height)
      }
      if !detail.immersive {
        if let issue = detail.issue {
          Text(issue).font(.footnote).foregroundStyle(.orange).padding()
        }
        if compact {
          HStack(spacing: 0) {
            Filmstrip(detail: detail)
            navigation
          }
        } else {
          Filmstrip(detail: detail)
          navigation.frame(maxWidth: 600)
        }
      }
    }.background(.black).navigationTitle(receipt.item.photo.filename)
      .ignoresSafeArea(edges: detail.immersive ? .all : [])

      #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar(.hidden, for: .tabBar)
        .toolbar(detail.immersive ? .hidden : .visible, for: .navigationBar)
        .statusBarHidden(detail.immersive)
      #endif
      .toolbar {
        if let full = detail.fullSize { CommandButton(full).labelStyle(.iconOnly) }
        if let edit = detail.edit { CommandButton(edit).labelStyle(.iconOnly) }
        CommandButton(detail.info).labelStyle(.iconOnly)
      }
      .sheet(
        isPresented: Binding(
          get: { detail.editing }, set: { if !$0 { session.invoke(detail.cancel.action) } })
      ) {
        LocationEditor(detail: detail, initial: assets.asset?.location)
      }
  }
}

private struct LocationEditor: View {
  @EnvironmentObject private var session: Session
  let detail: Detail
  @State private var position: MapCameraPosition

  init(detail: Detail, initial: CLLocation?) {
    self.detail = detail
    _position = State(
      initialValue: initial.map {
        .region(.init(center: $0.coordinate, latitudinalMeters: 1500, longitudinalMeters: 1500))
      } ?? .automatic)
  }

  var body: some View {
    NavigationStack {
      Map(position: $position).onMapCameraChange { context in
        // The initial viewport, layout changes and rotation are not location choices.
        guard position.positionedByUser else { return }
        let center = context.camera.centerCoordinate
        session.send(.center(latitude: center.latitude, longitude: center.longitude))
      }.overlay {
        Image(systemName: "plus.circle.fill").font(.title).foregroundStyle(.blue, .white)
          .allowsHitTesting(false).accessibilityHidden(true)
      }.navigationTitle(detail.locationTitle)
        #if os(iOS)
          .navigationBarTitleDisplayMode(.inline)
        #endif
        .toolbar {
          ToolbarItem(placement: .cancellationAction) { CommandButton(detail.cancel) }
          ToolbarItem(placement: .confirmationAction) { CommandButton(detail.save) }
          if let remove = detail.remove { ToolbarItem { CommandButton(remove) } }
        }
    }
    .frame(minWidth: 300, minHeight: 320)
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
              session.invoke(session.view.open, id: item.id)
            } label: {
              Thumbnail(url: Library.thumbnail(item.id), pixels: 200)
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
  @GestureState(resetTransaction: Transaction(animation: .snappy(duration: 0.24))) private
    var drag = CGSize.zero
  @GestureState private var scale: CGFloat = 1
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var previews: [String: PlatformImage] = [:]

  private func travel(_ width: CGFloat) -> CGFloat {
    guard zoom == 1, scale == 1, abs(drag.width) > abs(drag.height) else { return 0 }
    let control = drag.width < 0 ? detail.next : detail.previous
    return control.enabled ? min(width, max(-width, drag.width)) : drag.width * 0.12
  }

  var body: some View {
    GeometryReader { proxy in
      let size = proxy.size
      let image = assets.image ?? previews[receipt.id]
      let bounds = image?.size ?? size
      let factor = min(size.width / max(1, bounds.width), size.height / max(1, bounds.height))
      let fitted = CGSize(width: bounds.width * factor, height: bounds.height * factor)
      let magnification = min(6, max(1, zoom * scale))
      ZStack {
        Color.black
        ForEach(detail.pages) { page in
          let current = page.offset == 0
          ZStack {
            if let photo = current ? image : previews[page.id] {
              Image(platform: photo).resizable().scaledToFit()
                .scaleEffect(current ? magnification : 1)
                .offset(
                  current
                    ? clamp(translation: drag, scale: magnification, photo: fitted, canvas: size)
                    : .zero)
            } else {
              Image(systemName: "photo").font(.largeTitle).foregroundStyle(.tertiary)
            }
          }.frame(width: size.width, height: size.height).clipped()
            .offset(x: CGFloat(page.offset) * (size.width + 12) + travel(size.width))
            .transition(.identity)
        }
      }.frame(width: size.width, height: size.height).clipped().contentShape(Rectangle())
        .animation(reduceMotion ? nil : .snappy(duration: 0.24), value: receipt.id)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(receipt.item.photo.filename)
        .accessibilityIdentifier("viewerImage")
        .accessibilityAddTraits(.isImage)
        .onChange(of: receipt.id) {
          zoom = 1
          offset = .zero
        }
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
        .onTapGesture { session.invoke(detail.chrome.action) }
        .accessibilityAction(named: Text(detail.chrome.title)) {
          session.invoke(detail.chrome.action)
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
    }.task(id: detail.pages.map(\.id)) {
      let ids = detail.pages.sorted { abs($0.offset) < abs($1.offset) }.map(\.id)
      previews = previews.filter { ids.contains($0.key) }
      for id in ids where previews[id] == nil {
        let result = await Previews.shared.load(Library.thumbnail(id), pixels: 1200)
        guard !Task.isCancelled else { return }
        previews[id] = result
      }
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
