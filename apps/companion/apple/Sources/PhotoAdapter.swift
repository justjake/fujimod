import CompanionTypes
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
  private var pending: ((AssetResult) -> Void)?

  func perform(_ task: AssetTask, completion: @escaping (AssetResult) -> Void) {
    switch task {
    case .reset:
      reset()
      completion(AssetResult(editable: false, located: false, error: nil))
    case .fetch(let id):
      reset()
      pending = completion
      let token = generation
      Task {
        _ = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
        guard generation == token else { return }
        fetch(id: id)
      }
    case .write(let id, let point):
      pending = completion
      setLocation(id: id, point: point)
    }
  }

  func reset() {
    generation += 1
    report(error: "Canceled")
    if let request { PHImageManager.default().cancelImageRequest(request) }
    request = nil
    asset = nil
    image = nil
  }

  private func fetch(id: String) {
    let access = PHPhotoLibrary.authorizationStatus(for: .readWrite)
    guard access == .authorized || access == .limited else {
      return report(error: "Allow access to Photos in Settings.")
    }
    guard let found = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject
    else {
      return report(error: "Original unavailable")
    }
    let options = PHImageRequestOptions()
    options.deliveryMode = .highQualityFormat
    options.isNetworkAccessAllowed = true
    let token = generation
    request = PHImageManager.default().requestImage(
      for: found, targetSize: PHImageManagerMaximumSize, contentMode: .aspectFit,
      options: options
    ) { [weak self] result, _ in
      DispatchQueue.main.async {
        guard let self, self.generation == token else { return }
        self.request = nil
        self.asset = result == nil ? nil : found
        self.image = result
        self.report(error: result == nil ? "Original unavailable" : nil)
      }
    }
  }

  private func setLocation(id: String, point: Coordinates?) {
    guard let asset, asset.localIdentifier == id else {
      return report(error: "Original unavailable")
    }
    let token = generation
    let location = point.map { CLLocation(latitude: $0.latitude, longitude: $0.longitude) }
    Task {
      do {
        try await PHPhotoLibrary.shared().performChanges {
          PHAssetChangeRequest(for: asset).location = location
        }
        guard generation == token else { return }
        self.asset = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject
        report(error: self.asset == nil ? "Original unavailable" : nil)
      } catch {
        if generation == token { report(error: error.localizedDescription) }
      }
    }
  }

  private func report(error: String? = nil) {
    let reply = pending
    pending = nil
    reply?(
      AssetResult(
        editable: asset?.canPerform(.properties) == true,
        located: asset?.location != nil, error: error))
  }
}
