import Photos
import SwiftUI

#if os(macOS)
  typealias PlatformImage = NSImage
  extension Image { init(platform: PlatformImage) { self.init(nsImage: platform) } }
#else
  typealias PlatformImage = UIImage
  extension Image { init(platform: PlatformImage) { self.init(uiImage: platform) } }
#endif

extension ReadAccess {
  init(_ status: PHAuthorizationStatus) {
    switch status {
    case .authorized: self = .full
    case .limited: self = .limited
    case .notDetermined: self = .undetermined
    default: self = .denied
    }
  }
}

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

  func fetch(_ operation: UInt64, id: String) {
    let access = PHPhotoLibrary.authorizationStatus(for: .readWrite)
    guard access == .authorized || access == .limited else {
      return report(operation, failure: .denied)
    }
    guard let found = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject
    else {
      return report(operation, failure: .missing)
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
        self.report(operation, failure: result == nil ? .unavailable : nil)
      }
    }
  }

  func setLocation(_ operation: UInt64, id: String, point: [Double]?) {
    guard let asset, asset.localIdentifier == id else {
      return report(operation, failure: .missing)
    }
    let token = generation
    let location = point.map { CLLocation(latitude: $0[0], longitude: $0[1]) }
    Task {
      do {
        try await PHPhotoLibrary.shared().performChanges {
          PHAssetChangeRequest(for: asset).location = location
        }
        guard generation == token else { return }
        self.asset = PHAsset.fetchAssets(withLocalIdentifiers: [id], options: nil).firstObject
        report(operation, failure: self.asset == nil ? .missing : nil)
      } catch {
        if generation == token { report(operation, error: error.localizedDescription) }
      }
    }
  }

  private func report(_ operation: UInt64, failure: AssetFailure? = nil, error: String? = nil) {
    send?(
      .asset(
        request: operation, available: image != nil,
        editable: asset?.canPerform(.properties) == true,
        located: asset?.location != nil, failure: failure, error: error))
  }
}
