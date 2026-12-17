import CompanionTypes
import ImageIO
import SwiftUI

private enum PhotoFilter: String, CaseIterable {
  case all = "All"
  case unsaved = "Unsaved"
  case flagged = "Flagged"
  case rejects = "Rejects"
  case saved = "Saved"

  func matches(_ row: ImageRow) -> Bool {
    switch self {
    case .all: true
    case .unsaved: !row.saved
    case .flagged: row.flagged
    case .rejects: row.rejected
    case .saved: row.saved
    }
  }
}

extension ImageRow {
  fileprivate var reviewURL: URL {
    preview ? Library.folder.appending(path: key + ".preview") : Library.thumbnail(key)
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

struct CameraReview: View {
  @EnvironmentObject private var session: Session
  @State private var filter = PhotoFilter.all
  @State private var selecting = false
  @State private var expanded = false
  @State private var inspected: String?
  private var view: ConnectionScreen { session.view.connection }
  private var visible: [ImageRow] { view.gallery.filter(filter.matches) }
  private var available: [ImageRow] { visible.filter { !$0.saved } }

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
          VStack(spacing: 12) {
            filters
            if view.galleryPages > 1 { paging }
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
                    ReviewTile(row: row, selecting: selecting)
                  }
                  .buttonStyle(.plain)
                  .disabled(selecting && row.saved)
                  .accessibilityLabel(row.filename)
                  .accessibilityValue(row.saved ? "Saved" : row.selected ? "Selected" : "")
                  .accessibilityIdentifier(row.filename)
                }
              }
            }
            if view.galleryLoading {
              ProgressView().padding()
            } else if visible.isEmpty {
              ContentUnavailableView("No photos", systemImage: "photo.on.rectangle")
            }
          }
          .padding(.bottom, 96)
        }.id(view.galleryPage)
        if expanded {
          Color.black.opacity(0.54).ignoresSafeArea()
            .onTapGesture { expanded = false }
        }
        dock.padding(.horizontal, 16).padding(.bottom, 8)
      }
    }
    .navigationTitle(selecting ? "\(view.selected) Selected" : "Review")
    .toolbar {
      ToolbarItem(placement: .navigation) {
        if selecting {
          Button("Cancel") {
            send(.clearSelection)
            selecting = false
          }
        } else {
          ReceiverPicker(showName: true)
        }
      }
      if !selecting {
        ToolbarItemGroup(placement: .primaryAction) {
          ReviewHistoryButton()
          Button("Select") {
            expanded = false
            selecting = true
          }
          .accessibilityIdentifier("selectPhotos")
        }
      }
    }
    #if os(iOS)
      .toolbar(selecting ? .hidden : .automatic, for: .tabBar)
    #endif
    .navigationDestination(
      isPresented: Binding(
        get: { inspected != nil }, set: { if !$0 { inspected = nil } }
      )
    ) {
      if let key = inspected {
        CameraFrame(initial: key, keys: visible.map(\.key))
      }
    }
  }

  private var filters: some View {
    ScrollView(.horizontal, showsIndicators: false) {
      HStack(spacing: 6) {
        ForEach(PhotoFilter.allCases, id: \.self) { option in
          let active = filter == option
          Button {
            filter = option
          } label: {
            Text(option.rawValue).font(.subheadline.weight(.medium))
              .foregroundStyle(active ? .black : .white)
              .padding(.horizontal, 12).padding(.vertical, 10)
              .background(active ? Color.white : Color(white: 0.14), in: Capsule())
              .frame(minHeight: 44)
          }.buttonStyle(.plain).accessibilityAddTraits(active ? .isSelected : [])
        }
      }.padding(.horizontal, 16)
    }
  }

  private var paging: some View {
    HStack {
      Button("Previous", systemImage: "chevron.left") { send(.previous) }.disabled(!view.previous)
      Spacer()
      Text("Page \(view.galleryPage) of \(view.galleryPages)").foregroundStyle(.secondary)
      Spacer()
      Button("Next", systemImage: "chevron.right") { send(.next) }.disabled(!view.next)
    }.font(.subheadline).padding(.horizontal, 16).disabled(view.galleryLoading)
  }

  @ViewBuilder private func choose(_ name: String, _ icon: String, _ rows: [ImageRow]) -> some View
  {
    Button {
      send(.choose(keys: rows.map(\.key), download: false))
      expanded = false
      selecting = true
    } label: {
      HStack {
        Label(name, systemImage: icon)
        Spacer()
        Text("\(rows.count)").foregroundStyle(.secondary)
      }.frame(minHeight: 48).contentShape(Rectangle())
    }.disabled(rows.isEmpty || view.galleryLoading)
  }

  private var dock: some View {
    VStack(spacing: 0) {
      if expanded {
        Capsule().fill(.secondary).frame(width: 38, height: 5).padding(.top, 8)
        VStack(spacing: 0) {
          choose("Select Rejects", "xmark.circle", available.filter(\.rejected))
          Divider()
          choose("Select Flagged", "flag", available.filter(\.flagged))
          Divider()
          choose(
            view.galleryPages > 1 ? "Select Page" : "Select All", "checkmark.circle", available)
          Divider()
          Button {
            send(.done)
          } label: {
            Label("Done", systemImage: "checkmark")
              .frame(maxWidth: .infinity, minHeight: 46, alignment: .leading)
              .contentShape(Rectangle())
          }.accessibilityHint("End camera browsing")
          Divider()
        }.padding(.horizontal, 18)
      }
      HStack(spacing: 10) {
        if selecting {
          Button {
            send(.download)
          } label: {
            Label("Import \(view.selected)", systemImage: "square.and.arrow.down")
              .font(.headline).frame(maxWidth: .infinity, minHeight: 46)
              .background(.white, in: Capsule()).foregroundStyle(.black)
          }.disabled(view.selected == 0 || view.galleryLoading)
        } else {
          Button {
            send(.choose(keys: available.map(\.key), download: true))
          } label: {
            HStack {
              Label(
                view.galleryPages > 1 ? "Import Page" : "Import Unsaved",
                systemImage: "square.and.arrow.down"
              ).font(.headline)
              Text("\(available.count)").foregroundStyle(.secondary)
              Spacer(minLength: 0)
            }.frame(minHeight: 46).contentShape(Rectangle())
          }.disabled(available.isEmpty || view.galleryLoading).padding(.leading, 10)
          Button {
            withAnimation(.snappy) { expanded.toggle() }
          } label: {
            Image(systemName: expanded ? "chevron.down" : "chevron.up").font(.headline)
              .frame(width: 42, height: 42).background(.white.opacity(0.12), in: Circle())
          }.accessibilityLabel(expanded ? "Collapse" : "More actions")
        }
      }.padding(8)
    }
    .buttonStyle(.plain).frame(maxWidth: 560)
    .reviewGlass()
  }
}

extension View {
  @ViewBuilder fileprivate func reviewGlass() -> some View {
    if #available(iOS 26, macOS 26, *) {
      glassEffect(.regular, in: .rect(cornerRadius: 26))
    } else {
      background(.regularMaterial, in: .rect(cornerRadius: 26))
    }
  }
}

private struct CameraImage: View {
  let row: ImageRow
  var fit = false
  var body: some View {
    let url = row.reviewURL
    Rectangle().fill(.white.opacity(0.08))
      .overlay {
        AsyncImage(url: url) { image in
          image.resizable().aspectRatio(contentMode: fit ? .fit : .fill)
        } placeholder: {
          Image(systemName: "photo").foregroundStyle(.secondary)
        }
      }.clipped()
  }
}

private struct ReviewTile: View {
  let row: ImageRow
  let selecting: Bool
  var body: some View {
    CameraImage(row: row).aspectRatio(1.5, contentMode: .fit)
      .overlay {
        LinearGradient(
          colors: [.black.opacity(0.44), .clear, .black.opacity(0.73)],
          startPoint: .top, endPoint: .bottom)
      }
      .overlay {
        VStack {
          HStack {
            if row.saved {
              Label("Saved", systemImage: "checkmark").font(.caption2.bold())
                .padding(.horizontal, 8).padding(.vertical, 4)
                .background(.black.opacity(0.48), in: Capsule())
            }
            Spacer()
            if row.protected { Image(systemName: "lock.fill") }
            if row.flagged { Image(systemName: "flag.fill") }
            if row.rejected { Image(systemName: "xmark.circle.fill") }
            if selecting && !row.saved {
              Image(systemName: row.selected ? "checkmark.circle.fill" : "circle")
                .font(.title3).foregroundStyle(.white, .blue)
            }
          }
          Spacer()
          HStack(spacing: 2) {
            Text(row.name).monospacedDigit().lineLimit(1)
            Spacer(minLength: 2)
            Text(String(repeating: "★", count: Int(row.rating))).foregroundStyle(.yellow)
          }.font(.caption.weight(.semibold)).minimumScaleFactor(0.65)
        }.padding(10).foregroundStyle(.white).shadow(radius: 2)
      }.contentShape(Rectangle())
  }
}

private struct CameraFrame: View {
  @EnvironmentObject private var session: Session
  @Environment(\.dismiss) private var dismiss
  @State private var current: String?
  @State private var order: [String]
  @State private var showInfo = false
  private var view: ConnectionScreen { session.view.connection }
  private var rows: [ImageRow] {
    order.compactMap { key in view.gallery.first { $0.key == key } }
  }

  init(initial: String, keys: [String]) {
    _current = State(initialValue: initial)
    _order = State(initialValue: keys)
  }

  var body: some View {
    if let row = rows.first(where: { $0.key == current }) {
      GeometryReader { geometry in
        ScrollView {
          VStack(spacing: 12) {
            HStack {
              if let date = row.date {
                Text("\(row.day) · \(date.formatted(date: .omitted, time: .shortened))")
              }
              Spacer()
              if row.protected { Image(systemName: "lock.fill").accessibilityLabel("Protected") }
              Label(
                row.saved ? "Saved" : "Camera only", systemImage: row.saved ? "checkmark" : "camera"
              )
            }.font(.subheadline).foregroundStyle(.secondary).padding(.horizontal)
            ScrollView(.horizontal) {
              LazyHStack(spacing: 0) {
                ForEach(rows, id: \.key) { image in
                  CameraImage(row: image, fit: true).containerRelativeFrame(.horizontal)
                }
              }.scrollTargetLayout()
            }
            .scrollIndicators(.hidden).scrollTargetBehavior(.paging)
            .scrollPosition(id: Binding(get: { current }, set: { if let id = $0 { current = id } }))
            .frame(height: min(geometry.size.width * 0.75, max(200, geometry.size.height * 0.51)))
            Button {
              showInfo = true
            } label: {
              HStack(spacing: 12) {
                PreviewHistogram(url: row.reviewURL)
                VStack(alignment: .leading, spacing: 5) {
                  if !row.exposure.isEmpty {
                    Text(row.exposure.joined(separator: "  ")).font(.subheadline)
                  }
                  Text(row.details).font(.subheadline).foregroundStyle(.secondary)
                }
                Spacer()
                Image(systemName: "chevron.right").foregroundStyle(.secondary)
              }.padding(.horizontal).frame(minHeight: 44).contentShape(Rectangle())
            }.buttonStyle(.plain)
            Spacer(minLength: 10)
            strip(row)
            marks(row)
          }.padding(.vertical, 8).frame(minHeight: geometry.size.height)
        }
      }
      .safeAreaInset(edge: .bottom) {
        Button {
          dismiss()
          session.connect(.browse(.choose(keys: [row.key], download: true)))
        } label: {
          Label(
            row.saved ? "Saved" : "Import",
            systemImage: row.saved ? "checkmark" : "square.and.arrow.down"
          )
          .font(.headline).frame(maxWidth: 330, minHeight: 54)
          .foregroundStyle(.black).background(.white, in: Capsule())
        }.buttonStyle(.plain).disabled(row.saved || view.galleryLoading).padding(.bottom, 10)
      }
      .background(.black)
      .navigationTitle(row.name)
      #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar(.hidden, for: .tabBar)
      #endif
      .toolbar {
        ToolbarItem(placement: .primaryAction) {
          Button("Photo info", systemImage: "info.circle") { showInfo = true }
        }
      }
      .sheet(isPresented: $showInfo) {
        NavigationStack {
          Form {
            LabeledContent("File", value: row.filename)
            if let date = row.date { LabeledContent("Captured", value: date.formatted()) }
            LabeledContent("Original", value: row.details)
            if !row.exposure.isEmpty {
              LabeledContent("Exposure", value: row.exposure.joined(separator: "  "))
            }
            LabeledContent("Protection", value: row.protected ? "On" : "Off")
            LabeledContent(
              "Camera rating", value: row.cameraRating.map { "\($0) / 5" } ?? "Unavailable")
            LabeledContent("Companion rating", value: "\(row.rating) / 5")
          }.formStyle(.grouped).navigationTitle("Photo info")
            .toolbar {
              ToolbarItem(placement: .confirmationAction) { Button("Done") { showInfo = false } }
            }
        }.presentationDetents([.medium, .large])
      }
    }
  }

  private func strip(_ row: ImageRow) -> some View {
    ScrollViewReader { proxy in
      ScrollView(.horizontal, showsIndicators: false) {
        HStack(spacing: 5) {
          ForEach(rows, id: \.key) { image in
            Button {
              current = image.key
            } label: {
              CameraImage(row: image).frame(width: 48, height: 48)
                .clipShape(.rect(cornerRadius: 6))
                .overlay {
                  if row.key == image.key {
                    RoundedRectangle(cornerRadius: 6).strokeBorder(.white, lineWidth: 2)
                  }
                }
            }.buttonStyle(.plain).id(image.key).accessibilityLabel(image.filename)
          }
        }.padding(.horizontal, 12)
      }
      .onChange(of: row.key, initial: true) { proxy.scrollTo(row.key, anchor: .center) }
    }
  }

  private func marks(_ row: ImageRow) -> some View {
    HStack(spacing: 0) {
      mark(row, .reject, "Reject", "xmark.circle", row.rejected, .red)
      Spacer(minLength: 0)
      ForEach(1...5, id: \.self) { star in
        mark(row, .rate(UInt8(star)), "\(star) stars", "star", star <= Int(row.rating), .yellow)
      }
      Spacer(minLength: 0)
      mark(row, .flag, "Flag", "flag", row.flagged, .blue)
    }.buttonStyle(.plain).frame(maxWidth: 480).padding(.horizontal, 6)
  }

  private func mark(
    _ row: ImageRow, _ edit: ReviewEdit, _ label: String, _ icon: String,
    _ active: Bool, _ color: Color
  ) -> some View {
    Button {
      session.connect(.browse(.mark(key: row.key, edit: edit)))
    } label: {
      Image(systemName: active ? icon + ".fill" : icon).font(.title2)
        .foregroundStyle(active ? color : icon == "star" ? Color.gray : .white)
        .frame(maxWidth: .infinity, minHeight: 52).contentShape(Rectangle())
    }.accessibilityLabel(label).accessibilityAddTraits(active ? .isSelected : [])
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
