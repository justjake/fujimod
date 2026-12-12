import MapKit
import Photos
import SwiftUI

struct PhotosGrid: View {
  @ObservedObject var session: Session
  @State private var imported = false
  private let columns = Array(repeating: GridItem(.flexible(), spacing: 2), count: 3)

  var body: some View {
    NavigationStack {
      VStack(spacing: 12) {
        Picker("Source", selection: $imported) {
          Text("On Camera").tag(false)
          Text("Imported").tag(true)
        }.pickerStyle(.segmented).padding(.horizontal)
        if imported {
          history
        } else if let gallery = session.status.gallery {
          cameraGrid(gallery)
        } else if session.status.phase == .importing {
          VStack(spacing: 14) {
            ProgressView(value: session.status.fraction).frame(maxWidth: 250)
            Text("Saving \(session.status.saved) of \(session.status.total)").font(.headline)
          }.frame(maxHeight: .infinity)
        } else {
          waiting
        }
      }.navigationTitle("Photos")
        .onChange(of: session.status.phase) { previous, current in
          if current == .complete && session.status.saved > 0 && previous == .importing {
            imported = true
          }
        }
        #if DEBUG
          .onAppear { if UserDefaults.standard.bool(forKey: "ShowImported") { imported = true } }
        #endif
    }
  }
  @ViewBuilder private var history: some View {
    if session.history.isEmpty {
      ContentUnavailableView("No imports", systemImage: "photo.stack")
    } else {
      ScrollView {
        LazyVGrid(columns: columns, spacing: 2) {
          ForEach(session.history) { receipt in
            NavigationLink {
              PhotoDetail(receipt: receipt)
            } label: {
              Thumbnail(receipt: receipt)
                .overlay(alignment: .bottomTrailing) {
                  if receipt.tagged {
                    Image(systemName: "location.fill").font(.caption).shadow(radius: 3).padding(7)
                  }
                }
                .accessibilityLabel(receipt.item.photo.filename)
            }
          }
        }
      }
    }
  }
  private var waiting: some View {
    let ready = session.status.phase == .listening || session.status.phase == .complete
    let choosing = session.status.choose
    return ContentUnavailableView {
      Label(
        session.camera == nil
          ? "No camera registered" : choosing ? "Waiting for camera" : session.camera!,
        systemImage: choosing ? "wifi" : "camera")
    } description: {
      if let issue = session.issue {
        Text(issue)
      } else if session.camera == nil {
        Text("Register a PC AUTO SAVE destination in Camera.")
      } else if choosing {
        Text("On the camera, select PC AUTO SAVE → \(session.name).")
      } else if ready {
        Text("Choose which photos to save from the next PC AUTO SAVE session.")
      } else if session.busy {
        ProgressView()
      }
    } actions: {
      if ready {
        Button(choosing ? "Cancel" : "Choose photos") {
          session.galleryAction(.init(action: "choose", enabled: !choosing))
        }.buttonStyle(.borderedProminent).tint(.blue)
      } else if !session.busy && session.camera != nil {
        Button("Start receiving") { session.listen(register: false) }.buttonStyle(
          .borderedProminent
        ).tint(.blue)
      }
    }
  }
  private func cameraGrid(_ gallery: Status.Gallery) -> some View {
    VStack(spacing: 10) {
      HStack {
        Text(session.status.camera).font(.subheadline).foregroundStyle(.secondary)
        Spacer()
        Button("Done") { session.galleryAction(.init(action: "done")) }
      }.padding(.horizontal)
      if gallery.loading { ProgressView().controlSize(.small) }
      ScrollView {
        LazyVGrid(columns: columns, spacing: 2) {
          ForEach(gallery.items) { item in
            let chosen = gallery.selected[String(item.handle)] != nil
            Button {
              session.galleryAction(.init(action: "toggle", handle: item.handle))
            } label: {
              CameraCell(item: item, selected: chosen)
            }.disabled(item.saved || gallery.loading)
              .accessibilityLabel(item.photo.filename)
              .accessibilityValue(item.saved ? "Imported" : chosen ? "Selected" : "Not selected")
          }
        }
      }.id(gallery.page)
      if gallery.pages > 1 {
        HStack {
          Button("Previous", systemImage: "chevron.left") {
            session.galleryAction(.init(action: "previous"))
          }.disabled(gallery.page == 0 || gallery.loading)
          Spacer()
          Text("\(gallery.page+1) / \(gallery.pages)").monospacedDigit()
          Spacer()
          Button("Next", systemImage: "chevron.right") {
            session.galleryAction(.init(action: "next"))
          }.disabled(gallery.page + 1 == gallery.pages || gallery.loading)
        }.labelStyle(.iconOnly).padding(.horizontal, 24)
      }
      Button {
        session.galleryAction(.init(action: "download"))
      } label: {
        Label(
          gallery.selected.isEmpty ? "Import" : "Import \(gallery.selected.count)",
          systemImage: "square.and.arrow.down"
        )
        .font(.headline).frame(maxWidth: .infinity)
      }.buttonStyle(.borderedProminent).controlSize(.large).tint(.blue)
        .disabled(gallery.selected.isEmpty || gallery.loading).padding(.horizontal)
    }.padding(.bottom, 8)
  }
}

private struct CameraCell: View {
  let item: Status.Gallery.Item
  let selected: Bool
  @State private var image: UIImage?
  var body: some View {
    Color(white: 0.11).aspectRatio(1, contentMode: .fit)
      .overlay {
        if let image {
          Image(uiImage: image).resizable().scaledToFill()
        } else {
          Image(systemName: "photo").foregroundStyle(.secondary)
        }
      }.clipped().overlay(alignment: .bottomLeading) {
        Text(item.photo.filename).lineLimit(1).font(.caption2.monospacedDigit())
          .padding(5).frame(maxWidth: .infinity, alignment: .leading)
          .background(.black.opacity(0.65))
      }.overlay(alignment: .topTrailing) {
        Image(
          systemName: item.saved
            ? "checkmark.icloud.fill" : selected ? "checkmark.circle.fill" : "circle"
        )
        .font(.title3).symbolRenderingMode(.palette)
        .foregroundStyle(.white, selected ? Color.blue : Color.black.opacity(0.65)).shadow(
          radius: 2
        ).padding(7)
      }.contentShape(Rectangle())
      .task(id: item.id) {
        let path =
          item.saved
          ? Library.thumbnail(item.id) : Library.folder.appending(path: item.id + ".preview")
        if item.saved || item.preview { image = UIImage(contentsOfFile: path.path) }
      }
  }
}

struct PhotoDetail: View {
  let receipt: Receipt
  @State private var image: UIImage?
  @State private var asset: PHAsset?
  @State private var issue: String?
  @State private var loading = false
  @State private var editing = false
  @State private var position: MapCameraPosition = .automatic
  @State private var center: CLLocationCoordinate2D?
  @State private var request: PHImageRequestID?
  var body: some View {
    ScrollView {
      if let image { Image(uiImage: image).resizable().scaledToFit() }
      VStack(spacing: 15) {
        if let asset {
          Button(
            asset.location == nil ? "Add location" : "Adjust location",
            systemImage: "mappin.and.ellipse"
          ) {
            center = asset.location?.coordinate
            if let center {
              position = .region(
                MKCoordinateRegion(
                  center: center, latitudinalMeters: 1500, longitudinalMeters: 1500))
            }
            editing = true
          }.disabled(!asset.canPerform(.properties))
        } else if receipt.assetID != nil {
          if loading {
            ProgressView()
          } else {
            Button("View in full size", systemImage: "arrow.up.left.and.arrow.down.right") {
              Task { await access() }
            }.disabled(receipt.item.photo.filename.lowercased().hasSuffix(".mov"))
          }
        }
        if let issue { Text(issue).foregroundStyle(.orange).font(.footnote) }
        LabeledContent("Camera", value: receipt.item.camera)
        if let date = receipt.item.photo.time {
          LabeledContent("Captured", value: date.formatted())
        }
        LabeledContent("Saved", value: receipt.saved.formatted())
        LabeledContent("Geotag at import", value: receipt.tagged ? "Added" : "None")
        LabeledContent(
          "Size",
          value: ByteCountFormatter.string(
            fromByteCount: Int64(receipt.item.photo.size), countStyle: .file))
      }.padding()
    }.navigationTitle(receipt.item.photo.filename).navigationBarTitleDisplayMode(.inline)
      .onAppear {
        if image == nil { image = UIImage(contentsOfFile: Library.thumbnail(receipt.id).path) }
      }
      .onDisappear { if let request { PHImageManager.default().cancelImageRequest(request) } }
      .sheet(isPresented: $editing) {
        NavigationStack {
          Map(position: $position).onMapCameraChange { center = $0.region.center }
            .overlay {
              Image(systemName: "plus.circle.fill").font(.title).foregroundStyle(.blue, .white)
                .allowsHitTesting(false)
            }
            .navigationTitle("Photo location").navigationBarTitleDisplayMode(.inline)
            .toolbar {
              ToolbarItem(placement: .cancellationAction) { Button("Cancel") { editing = false } }
              ToolbarItem(placement: .confirmationAction) {
                Button("Save") {
                  if let center {
                    saveLocation(CLLocation(latitude: center.latitude, longitude: center.longitude))
                  }
                }.disabled(center == nil)
              }
              if asset?.location != nil {
                ToolbarItem(placement: .bottomBar) {
                  Button("Remove location", role: .destructive) { saveLocation(nil) }
                }
              }
            }
        }
      }
  }
  @MainActor private func access() async {
    guard let id = receipt.assetID else { return }
    loading = true
    issue = nil
    let permission = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
    guard permission == .authorized || permission == .limited,
      let found = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject
    else {
      loading = false
      issue = "This photo is missing or unavailable to FujiMod in Photos."
      return
    }
    let options = PHImageRequestOptions()
    options.deliveryMode = .highQualityFormat
    options.isNetworkAccessAllowed = true
    request = PHImageManager.default().requestImage(
      for: found, targetSize: PHImageManagerMaximumSize,
      contentMode: .aspectFit, options: options
    ) { result, info in
      DispatchQueue.main.async {
        loading = false
        if let result {
          image = result
          asset = found
        } else {
          issue = "Couldn’t load the photo."
        }
      }
    }
  }
  private func saveLocation(_ location: CLLocation?) {
    guard let asset else { return }
    editing = false
    Task {
      do {
        try await PHPhotoLibrary.shared().performChanges {
          PHAssetChangeRequest(for: asset).location = location
        }
        self.asset =
          PHAsset.fetchAssets(withLocalIdentifiers: [asset.localIdentifier], options: nil)
          .firstObject
      } catch { issue = error.localizedDescription }
    }
  }
}
