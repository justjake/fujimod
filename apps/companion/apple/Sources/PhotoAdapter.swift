import Photos
import SwiftUI

#if os(macOS)
  typealias PlatformImage = NSImage
  extension Image { init(platform: PlatformImage) { self.init(nsImage: platform) } }
#else
  typealias PlatformImage = UIImage
  extension Image { init(platform: PlatformImage) { self.init(uiImage: platform) } }
#endif

@MainActor final class PhotoAdapter: ObservableObject {
  @Published private(set) var image: PlatformImage?
  private(set) var asset: PHAsset?
  private var request: PHImageRequestID?
  private var generation = 0
  var send: ((Input) -> Void)?

  func reset() {
    generation += 1
    if let request { PHImageManager.default().cancelImageRequest(request) }
    request = nil
    asset = nil
    image = nil
  }

  func execute(_ command: Operation, photo: String) {
    guard let id = command.id else { return }
    let token = generation
    Task { [self] in
      if command.effect == .fetch {
        let permission = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
        guard generation == token else { return }
        send?(
          .init(event: "photoAccess", granted: permission == .authorized || permission == .limited))
        guard permission == .authorized || permission == .limited else {
          report(photo, "Allow access to this photo in Settings.")
          return
        }
        guard let found = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject
        else {
          report(
            photo,
            permission == .limited
              ? "This photo isn’t shared with FujiMod." : "This photo is no longer in Photos.")
          return
        }
        let options = PHImageRequestOptions()
        options.deliveryMode = .highQualityFormat
        options.isNetworkAccessAllowed = true
        request = PHImageManager.default().requestImage(
          for: found, targetSize: PHImageManagerMaximumSize, contentMode: .aspectFit,
          options: options
        ) { [weak self] result, _ in
          DispatchQueue.main.async {
            guard let self, self.generation == token else { return }
            self.asset = found
            self.image = result
            self.report(photo, result == nil ? "Couldn’t load the photo." : nil)
          }
        }
      } else if let asset, asset.localIdentifier == id {
        let location = command.point.map { CLLocation(latitude: $0[0], longitude: $0[1]) }
        do {
          try await PHPhotoLibrary.shared().performChanges {
            PHAssetChangeRequest(for: asset).location = location
          }
          guard generation == token else { return }
          self.asset = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject
          report(photo, nil)
        } catch {
          if generation == token { report(photo, error.localizedDescription) }
        }
      }
    }
  }
  private func report(_ photo: String, _ error: String?) {
    send?(
      .init(
        event: "asset", id: photo, available: image != nil,
        editable: asset?.canPerform(.properties) == true,
        located: asset?.location != nil, error: error))
  }
}
