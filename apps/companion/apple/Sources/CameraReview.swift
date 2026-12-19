import CompanionTypes
import ImageIO
import SwiftUI

private enum PhotoFilter: String, CaseIterable {
  case all = "All"
  case unsaved = "Unsaved"
  case saved = "Saved"

  func matches(_ row: ImageRow) -> Bool {
    switch self {
    case .all: true
    case .unsaved: !row.saved
    case .saved: row.saved
    }
  }
}

private enum Comparison: String, CaseIterable {
  case minimum = "At Least"
  case exact = "Exactly"
  case maximum = "At Most"

  var symbol: String {
    switch self {
    case .minimum: "≥"
    case .exact: "="
    case .maximum: "≤"
    }
  }
}

private struct RatingFilter: Equatable {
  let comparison: Comparison
  let stars: UInt8

  var range: ClosedRange<UInt8> {
    switch comparison {
    case .minimum: stars...5
    case .exact: stars...stars
    case .maximum: 0...stars
    }
  }
}

extension ImageRow {
  fileprivate var reviewURL: URL {
    preview.map { URL(fileURLWithPath: $0) } ?? Library.thumbnail(key)
  }
  fileprivate var name: String { (filename as NSString).deletingPathExtension }
  fileprivate var date: Date? { Capture.date(captureDate) }
  fileprivate var day: String {
    guard let date else { return "Unknown date" }
    if Calendar.current.isDateInToday(date) { return "Today" }
    if Calendar.current.isDateInYesterday(date) { return "Yesterday" }
    return date.formatted(date: .abbreviated, time: .omitted)
  }
  fileprivate var details: String {
    let dimensions =
      width > 0 && height > 0 && width != .max && height != .max ? "\(width) × \(height)" : nil
    return [
      dimensions, (filename as NSString).pathExtension.uppercased(),
      ByteCountFormatter.string(fromByteCount: Int64(size), countStyle: .file),
    ]
    .compactMap { $0 }.joined(separator: "  ·  ")
  }
}

private struct DayGroup: Identifiable {
  let id: String
  var rows: [ImageRow]
}

struct ReviewSelectionButton: View {
  let selecting: Bool
  let action: () -> Void

  var body: some View {
    Button {
      withAnimation(.snappy) { action() }
    } label: {
      if selecting {
        Image(systemName: "xmark")
      } else {
        Text("Select").fontWeight(.medium)
      }
    }
    .accessibilityLabel(selecting ? "Cancel" : "Select")
    .accessibilityIdentifier(selecting ? "cancelPhotoSelection" : "selectPhotos")
  }
}

struct CameraReview: View {
  @EnvironmentObject private var session: Session
  @State private var filter = PhotoFilter.all
  @State private var rating: RatingFilter?
  @State private var selecting = false
  @State private var showingDeleteUnavailable = false
  @Namespace private var photoSource
  @State private var inspected: String?
  private var view: ConnectionScreen { session.view.connection }
  private var ratings: ClosedRange<UInt8> { rating?.range ?? 0...5 }
  private var visible: [ImageRow] {
    view.gallery.filter { filter.matches($0) && ratings.contains($0.rating) }
  }

  private var days: [DayGroup] {
    var groups: [DayGroup] = []
    for row in visible {
      let day = row.day
      if let index = groups.firstIndex(where: { $0.id == day }) {
        groups[index].rows.append(row)
      } else {
        groups.append(DayGroup(id: day, rows: [row]))
      }
    }
    return groups
  }

  private func send(_ action: GalleryAction) { session.connect(.browse(action)) }

  var body: some View {
    GeometryReader { area in
      ZStack(alignment: .bottom) {
        ScrollView {
          LazyVStack(spacing: 12) {
            filters
            ForEach(days) { day in
              HStack {
                Text(day.id).font(.headline)
                Spacer()
                Text(day.rows.count == 1 ? "1 photo" : "\(day.rows.count) photos")
                  .font(.subheadline).foregroundStyle(.secondary)
              }.padding(.horizontal, 16)
              LazyVGrid(
                columns: Array(
                  repeating: GridItem(.flexible(), spacing: 2),
                  count: area.size.width >= 650 ? 4 : 2), spacing: 2
              ) {
                ForEach(day.rows, id: \.key) { row in
                  Button {
                    if selecting { send(.toggle(handle: row.handle)) } else { inspected = row.key }
                  } label: {
                    CameraImage(row: row)
                      .reviewTile(
                        saved: row.saved, protected: row.protected, rating: row.rating,
                        selected: selecting && row.selected)
                  }
                  .buttonStyle(.plain)
                  .matchedTransitionSource(id: row.key, in: photoSource)
                  .accessibilityAddTraits(row.selected ? .isSelected : [])
                  .accessibilityLabel(row.filename)
                  .accessibilityValue(row.saved ? "Saved" : row.selected ? "Selected" : "")
                  .accessibilityIdentifier(row.filename)
                }
              }
            }
            if view.gallery.count < Int(view.galleryCount) {
              ProgressView().padding()
                .task(id: view.galleryLoading || view.scanning != nil) {
                  guard !view.galleryLoading, view.scanning == nil else { return }
                  send(.loadMore(loaded: UInt32(view.gallery.count)))
                }
            } else if visible.isEmpty {
              ContentUnavailableView("No photos", systemImage: "photo.on.rectangle")
            }
          }
          .padding(.bottom, 96)
        }.disabled(view.scanning != nil)
        dock.padding(.horizontal, 16).padding(.bottom, 8)
      }
    }
    .toolbar {
      ToolbarItem(placement: .primaryAction) { ReviewHistoryButton() }
      #if compiler(>=6.2)
        if #available(iOS 26, macOS 26, *) {
          ToolbarSpacer(.fixed, placement: .primaryAction)
        }
      #endif
      ToolbarItem(placement: .primaryAction) {
        ReviewSelectionButton(selecting: selecting) {
          if selecting { send(.clearSelection) }
          selecting.toggle()
        }
      }
    }
    #if os(iOS)
      .toolbar(selecting ? .hidden : .automatic, for: .tabBar)
    #endif
    .alert("Camera deletion unavailable", isPresented: $showingDeleteUnavailable) {
      Button("OK", role: .cancel) {}
    } message: {
      Text("Use the camera’s playback menu to delete photos from its SD card.")
    }
    .navigationDestination(
      isPresented: Binding(
        get: { inspected != nil }, set: { if !$0 { inspected = nil } }
      )
    ) {
      if let key = inspected {
        CameraFrame(initial: key, keys: visible.map(\.key), source: photoSource)
      }
    }
  }

  private var filters: some View {
    ScrollView(.horizontal, showsIndicators: false) {
      HStack(spacing: 6) {
        ForEach(PhotoFilter.allCases, id: \.self) { option in
          let active = filter == option
          Button {
            guard !active else { return }
            if selecting { send(.clearSelection) }
            filter = option
          } label: {
            Text(option.rawValue).font(.subheadline.weight(.medium))
              .foregroundStyle(active ? .black : .white)
              .padding(.horizontal, 12).padding(.vertical, 10)
              .background(active ? Color.white : Color(white: 0.14), in: Capsule())
              .frame(minHeight: 44)
          }.buttonStyle(.plain).accessibilityAddTraits(active ? .isSelected : [])
        }
        ratingMenu
      }.padding(.horizontal, 16).disabled(view.scanning != nil)
    }
  }

  private func setRating(_ next: RatingFilter?) {
    guard rating != next else { return }
    if selecting { send(.clearSelection) }
    rating = next
  }

  private var ratingMenu: some View {
    Menu {
      Button("Any Rating", systemImage: rating == nil ? "checkmark" : "star") { setRating(nil) }
      ForEach(Comparison.allCases, id: \.self) { comparison in
        Menu(comparison.rawValue) {
          ForEach((1...5).reversed(), id: \.self) { count in
            let option = RatingFilter(comparison: comparison, stars: UInt8(count))
            Button {
              setRating(option)
            } label: {
              let text = String(repeating: "★", count: count)
              if rating == option {
                Label(text, systemImage: "checkmark")
              } else {
                Text(text)
              }
            }.accessibilityLabel(count == 1 ? "1 star" : "\(count) stars")
          }
        }
      }
      Button("No Stars", systemImage: rating?.stars == 0 ? "checkmark" : "star.slash") {
        setRating(RatingFilter(comparison: .exact, stars: 0))
      }
    } label: {
      HStack(spacing: 5) {
        if let rating {
          Text(rating.stars == 0 ? "No Stars" : "\(rating.comparison.symbol) \(rating.stars)")
          if rating.stars > 0 { Image(systemName: "star.fill") }
        } else {
          Image(systemName: "star")
          Text("Rating")
        }
        Image(systemName: "chevron.down").font(.caption2.bold())
      }.font(.subheadline.weight(.medium))
        .foregroundStyle(rating == nil ? .white : .black)
        .padding(.horizontal, 12).padding(.vertical, 10)
        .background(rating == nil ? Color(white: 0.14) : Color.yellow, in: Capsule())
        .frame(minHeight: 44)
    }
    .accessibilityIdentifier("ratingFilter")
    .accessibilityLabel("Rating")
    .accessibilityValue(
      rating.map { "\($0.comparison.rawValue) \($0.stars) stars" } ?? "Any Rating")
  }

  @ViewBuilder private var dock: some View {
    if let completed = view.scanning {
      VStack(alignment: .leading, spacing: 6) {
        Text("Checking \(completed) of \(view.galleryCount)").font(.subheadline.monospacedDigit())
        ProgressView(value: Double(completed), total: Double(max(1, view.galleryCount)))
      }.padding().frame(maxWidth: 560).background(.regularMaterial, in: .capsule)
    } else {
      ReviewActionBar(
        importTitle: view.importCount > 0 ? "Import \(view.importCount)" : "Import",
        canImport: view.importCount > 0, canSelectAll: !view.galleryLoading,
        selectionValue: selecting ? "\(view.selected) selected" : "",
        download: {
          selecting = false
          send(.download)
        },
        selectAll: {
          selecting = true
          send(
            .selectAll(
              saved: filter == .all ? nil : filter == .saved, minimum: ratings.lowerBound,
              maximum: ratings.upperBound))
        },
        trash: {
          Button("Delete from camera", systemImage: "trash") {
            showingDeleteUnavailable = true
          }
          .accessibilityHint("Camera deletion unavailable")
          .disabled(view.selected == 0)
        }
      )
    }
  }
}

struct ReviewActionBar<Trash: View>: View {
  let importTitle: String
  let canImport: Bool
  let canSelectAll: Bool
  var selectionValue = ""
  let download: () -> Void
  let selectAll: () -> Void
  @ViewBuilder var trash: Trash

  var body: some View {
    HStack(spacing: 8) {
      Button(importTitle, systemImage: "square.and.arrow.down", action: download)
        .labelStyle(.iconOnly).buttonBorderShape(.circle)
        .disabled(!canImport)
        .frame(maxWidth: .infinity, alignment: .leading)
      Button("Select All", action: selectAll)
        .accessibilityValue(selectionValue)
        .disabled(!canSelectAll)
      trash
        .labelStyle(.iconOnly).buttonBorderShape(.circle)
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
    .lineLimit(1).minimumScaleFactor(0.75).frame(maxWidth: 560).reviewActions()
  }
}

extension View {
  @ViewBuilder func reviewActions() -> some View {
    if #available(iOS 26, macOS 26, *) {
      buttonStyle(.glass).controlSize(.large)
    } else {
      buttonStyle(.bordered).buttonBorderShape(.capsule).controlSize(.large)
    }
  }
}

private struct CameraImage: View {
  @EnvironmentObject private var session: Session
  let row: ImageRow
  var viewport: CGFloat?
  var body: some View {
    let url = row.reviewURL
    Rectangle().fill(.white.opacity(viewport == nil ? 0.08 : 0))
      .overlay {
        AsyncImage(url: url) { phase in
          if let image = phase.image {
            if let viewport {
              image.resizable().scaledToFit()
                .visualEffect { photo, proxy in
                  // Close the letterbox below the photo as its details slide into view.
                  let center = proxy.frame(in: .scrollView(axis: .vertical)).midY
                  let progress = min(1, max(0, 1 - 2 * center / max(viewport, 1)))
                  return photo.offset(y: progress * (viewport - proxy.size.height) / 2)
                }
            } else {
              image.resizable().scaledToFill()
            }
          } else {
            Image(systemName: "photo").foregroundStyle(.secondary)
              .task(id: phase.error != nil) {
                if phase.error != nil, row.preview != nil {
                  session.connect(.browse(.restorePreview(handle: row.handle, key: row.key)))
                }
              }
          }
        }.id(row.revision)
      }.clipped()
  }
}

extension View {
  func reviewTile(saved: Bool, protected: Bool, rating: UInt8, selected: Bool) -> some View {
    aspectRatio(1.5, contentMode: .fit)
      .overlay(alignment: .topLeading) {
        if saved {
          Text("Saved").font(.caption2.bold()).foregroundStyle(.white)
            .padding(.horizontal, 8).padding(.vertical, 4)
            .background(.black.opacity(0.48), in: Capsule()).padding(7)
        }
      }
      .overlay(alignment: .topTrailing) {
        if rating > 0 {
          Text(String(repeating: "★", count: Int(rating)))
            .font(.caption.bold()).foregroundStyle(.yellow)
            .shadow(color: .black.opacity(0.85), radius: 1.5, y: 1)
            .padding(8)
        }
      }
      .overlay(alignment: .bottomLeading) {
        if protected {
          Image(systemName: "lock.fill").font(.caption).foregroundStyle(.white)
            .shadow(color: .black, radius: 2).padding(8)
        }
      }
      .overlay(alignment: .bottomTrailing) {
        if selected {
          Image(systemName: "checkmark").font(.system(size: 13, weight: .bold))
            .foregroundStyle(.white).frame(width: 23, height: 23)
            .background(.blue, in: Circle())
            .overlay(Circle().strokeBorder(.white, lineWidth: 1.5))
            .shadow(color: .black.opacity(0.3), radius: 1, y: 1)
            .padding(7)
        }
      }
      .contentShape(Rectangle())
  }
}

private struct CameraFrame: View {
  @EnvironmentObject private var session: Session
  @Environment(\.dismiss) private var dismiss
  @State private var current: String?
  @State private var order: [String]
  @State private var showingInfo = false
  private let source: Namespace.ID
  private enum Section { case photo, info }

  init(initial: String, keys: [String], source: Namespace.ID) {
    _current = State(initialValue: initial)
    _order = State(initialValue: keys)
    self.source = source
  }

  var body: some View {
    // Keep the browsing order stable even when rating a photo changes its filter match.
    let byKey = Dictionary(
      session.view.connection.gallery.map { ($0.key, $0) }, uniquingKeysWith: { first, _ in first })
    if let current, let row = byKey[current] {
      let rows = order.compactMap { byKey[$0] }
      ScrollViewReader { proxy in
        VStack(spacing: 0) {
          GeometryReader { area in
            ScrollView {
              VStack(spacing: 0) {
                pager(rows, height: area.size.height)
                  .frame(height: area.size.height)
                  .id(Section.photo)
                details(row).id(Section.info)
              }
              .scrollTargetLayout()
            }
            .scrollIndicators(.hidden)
            .scrollTargetBehavior(.viewAligned)
            .onScrollGeometryChange(for: Bool.self) { geometry in
              geometry.contentOffset.y + geometry.contentInsets.top > 32
            } action: { _, revealed in
              withAnimation(.easeOut(duration: 0.15)) { showingInfo = revealed }
            }
            .overlay(alignment: .bottom) {
              if !showingInfo {
                strip(row, rows: rows).padding(.bottom, 10)
              }
            }
          }
          actions(row) {
            withAnimation(.snappy) {
              proxy.scrollTo(showingInfo ? Section.photo : Section.info, anchor: .top)
            }
          }
        }
      }
      .background(Color.black)
      .navigationTitle(
        row.date.map { "\(row.day) · \($0.formatted(date: .omitted, time: .shortened))" }
          ?? row.name
      )
      #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar(.hidden, for: .tabBar)
        .navigationTransition(.zoom(sourceID: current, in: source))
      #endif
    }
  }

  private func pager(_ rows: [ImageRow], height: CGFloat) -> some View {
    ScrollView(.horizontal) {
      LazyHStack(spacing: 0) {
        ForEach(rows, id: \.key) { image in
          CameraImage(row: image, viewport: height)
            .containerRelativeFrame(.horizontal)
            .frame(height: height)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(image.filename)
            .accessibilityIdentifier("reviewPhoto")
        }
      }.scrollTargetLayout()
    }
    .scrollIndicators(.hidden).scrollTargetBehavior(.paging)
    .scrollPosition(id: Binding(get: { current }, set: { if let id = $0 { current = id } }))
  }

  private func details(_ row: ImageRow) -> some View {
    VStack(alignment: .leading, spacing: 16) {
      VStack(alignment: .leading, spacing: 8) {
        if let date = row.date {
          Text(date.formatted(date: .long, time: .shortened)).font(.headline)
        }
        HStack {
          Label(row.filename, systemImage: row.saved ? "checkmark.circle" : "camera")
          Spacer()
          Text(row.saved ? "Saved" : "Camera only")
        }.foregroundStyle(.secondary)
      }
      Divider()
      HStack(spacing: 12) {
        PreviewHistogram(url: row.reviewURL)
        VStack(alignment: .leading, spacing: 5) {
          if !row.exposure.isEmpty {
            Text(row.exposure.joined(separator: "  ")).fontWeight(.medium)
          }
          Text(row.details).foregroundStyle(.secondary)
        }
      }
      Divider()
      LabeledContent("Protection", value: row.protected ? "On" : "Off")
      LabeledContent("Camera rating", value: row.cameraRating.map { "\($0) / 5" } ?? "Unavailable")
      LabeledContent("Companion rating", value: "\(row.rating) / 5")
    }
    .font(.subheadline)
    .padding(18)
    .background(.white.opacity(0.10), in: .rect(cornerRadius: 22))
    .padding(16)
  }

  private func actions(_ row: ImageRow, toggleInfo: @escaping () -> Void) -> some View {
    HStack(spacing: 8) {
      Button(
        "Photo info", systemImage: showingInfo ? "info.circle.fill" : "info.circle",
        action: toggleInfo
      )
      .accessibilityAddTraits(showingInfo ? .isSelected : [])
      .labelStyle(.iconOnly).buttonBorderShape(.circle).reviewActions()
      marks(row)
      Button {
        dismiss()
        session.connect(.browse(.downloadOne(key: row.key)))
      } label: {
        Label(
          row.saved ? "Saved" : "Import",
          systemImage: row.saved ? "checkmark" : "square.and.arrow.down")
      }
      .labelStyle(.iconOnly).buttonBorderShape(.circle).reviewActions().disabled(row.saved)
    }
    .frame(maxWidth: 390)
    .padding(.horizontal, 12).padding(.bottom, 8)
  }

  private func strip(_ row: ImageRow, rows: [ImageRow]) -> some View {
    ScrollViewReader { proxy in
      ScrollView(.horizontal, showsIndicators: false) {
        LazyHStack(spacing: 3) {
          ForEach(rows, id: \.key) { image in
            let selected = row.key == image.key
            Button {
              current = image.key
            } label: {
              CameraImage(row: image).frame(width: selected ? 54 : 26, height: 38)
                .clipShape(.rect(cornerRadius: 4))
                .overlay {
                  if selected {
                    RoundedRectangle(cornerRadius: 4).strokeBorder(.white, lineWidth: 2)
                  }
                }
            }.buttonStyle(.plain).id(image.key).accessibilityLabel(image.filename)
              .accessibilityAddTraits(selected ? .isSelected : [])
          }
        }.padding(.horizontal, 12)
      }
      .frame(height: 44)
      .defaultScrollAnchor(.center, for: .alignment)
      .onChange(of: row.key, initial: true) { proxy.scrollTo(row.key, anchor: .center) }
    }
  }

  private func marks(_ row: ImageRow) -> some View {
    HStack(spacing: 2) {
      ForEach(1...5, id: \.self) { star in
        let active = star <= Int(row.rating)
        Button {
          session.connect(.browse(.rate(key: row.key, stars: UInt8(star))))
        } label: {
          Image(systemName: active ? "star.fill" : "star").font(.title2)
            .foregroundStyle(active ? Color.yellow : .gray)
            .frame(maxWidth: .infinity, minHeight: 48).contentShape(Rectangle())
        }.accessibilityLabel("\(star) stars").accessibilityAddTraits(active ? .isSelected : [])
      }
    }.buttonStyle(.plain)
      .padding(.horizontal, 6)
      .background(.regularMaterial, in: Capsule())
  }
}

/// Display the luminance distribution of the preview already on the phone.
private struct PreviewHistogram: View {
  let url: URL
  @State private var bins: [Int] = []

  var body: some View {
    Canvas { context, size in
      guard let peak = bins.max(), peak > 0 else { return }
      let width = size.width / CGFloat(bins.count)
      for (index, count) in bins.enumerated() {
        let height = size.height * CGFloat(count) / CGFloat(peak)
        let bar = CGRect(
          x: CGFloat(index) * width, y: size.height - height, width: width, height: height)
        context.fill(Path(bar), with: .color(.white.opacity(0.85)))
      }
    }
    .frame(width: 88, height: 50)
    .background(.white.opacity(0.09), in: .rect(cornerRadius: 5))
    .accessibilityLabel("Preview histogram")
    .task(id: url) {
      bins = []
      let samples = await Task.detached(priority: .utility) { [url] in
        Self.histogram(url)
      }.value
      if !Task.isCancelled { bins = samples }
    }
  }

  nonisolated private static func histogram(_ url: URL) -> [Int] {
    let options =
      [
        kCGImageSourceCreateThumbnailFromImageAlways: true,
        kCGImageSourceThumbnailMaxPixelSize: 160,
      ] as CFDictionary
    guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
      let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options)
    else { return [] }
    var pixels = [UInt8](repeating: 0, count: image.width * image.height)
    return pixels.withUnsafeMutableBytes { buffer in
      guard
        let gray = CGContext(
          data: buffer.baseAddress, width: image.width, height: image.height,
          bitsPerComponent: 8, bytesPerRow: image.width, space: CGColorSpaceCreateDeviceGray(),
          bitmapInfo: CGImageAlphaInfo.none.rawValue)
      else { return [] }
      gray.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
      var counts = [Int](repeating: 0, count: 64)
      for pixel in buffer { counts[Int(pixel) >> 2] += 1 }
      return counts
    }
  }
}
