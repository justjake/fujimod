import Foundation
import ImageIO
import Photos
import UniformTypeIdentifiers

#if os(macOS)
  import AppKit
#else
  import UIKit
#endif

struct Capture: Codable {
  let filename: String
  let capture_date: String
  let size: UInt32
  var time: Date? {
    let stamp = String(capture_date.prefix(15))
    guard stamp.utf8.count == 15 else { return nil }
    let format = DateFormatter()
    format.locale = Locale(identifier: "en_US_POSIX")
    format.timeZone = .current
    format.dateFormat = "yyyyMMdd'T'HHmmss"
    guard let date = format.date(from: stamp), format.string(from: date) == stamp else {
      return nil
    }
    return date
  }
}

struct Delivery: Codable, Identifiable {
  let id: String
  let camera: String
  let photo: Capture
}

struct Receipt: Codable, Identifiable {
  let item: Delivery
  let saved: Date
  let tagged: Bool
  var assetID: String?
  var id: String { item.id }
}

enum Library {
  #if os(macOS)
    static let folder = URL.applicationSupportDirectory.appending(
      path: "com.fujimod.companion/Camera")
  #else
    static let folder = URL.applicationSupportDirectory.appending(path: "Camera")
  #endif
  static func thumbnail(_ key: String) -> URL { folder.appending(path: key + ".jpg") }
  static func history() -> [Receipt] {
    let files =
      (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil))
      ?? []
    return files.filter { $0.pathExtension == "saved" }.compactMap { url -> Receipt? in
      guard let data = try? Data(contentsOf: url) else { return nil }
      return try? JSONDecoder().decode(Receipt.self, from: data)
    }.sorted { $0.saved > $1.saved }
  }

  // Runs synchronously on the receiver thread. Only publish a receipt after PhotoKit commits.
  static func save(_ item: Delivery, core: AppCore) throws -> Receipt {
    let incoming = folder.appending(path: "incoming.part")
    let name = item.photo.filename
    let ext = (name as NSString).pathExtension
    guard let type = UTType(filenameExtension: ext),
      type.conforms(to: .image) || type.conforms(to: .movie)
    else { throw CocoaError(.fileReadUnsupportedScheme) }
    // PhotoKit validates the file extension even with a UTI and original filename.
    let path = folder.appending(path: "incoming").appendingPathExtension(ext)
    if FileManager.default.fileExists(atPath: path.path) {
      try FileManager.default.removeItem(at: path)
    }
    try FileManager.default.moveItem(at: incoming, to: path)
    defer { try? FileManager.default.removeItem(at: path) }
    let time = item.photo.time
    let fix = time.flatMap(core.closest)
    var receipt = Receipt(item: item, saved: Date(), tagged: fix != nil)
    let saved = folder.appending(path: item.id + ".saved")
    let pending = folder.appending(path: item.id + ".pending")
    try JSONEncoder().encode(receipt).write(to: pending, options: .atomic)
    let properties: [CFString: Any] = [
      kCGImageSourceCreateThumbnailFromImageAlways: true,
      kCGImageSourceCreateThumbnailWithTransform: true, kCGImageSourceThumbnailMaxPixelSize: 1200,
    ]
    if let source = CGImageSourceCreateWithURL(path as CFURL, nil),
      let image = CGImageSourceCreateThumbnailAtIndex(source, 0, properties as CFDictionary)
    {
      #if os(macOS)
        let data = NSBitmapImageRep(cgImage: image).representation(
          using: .jpeg, properties: [.compressionFactor: 0.88])
      #else
        let data = UIImage(cgImage: image).jpegData(compressionQuality: 0.88)
      #endif
      try? data?.write(
        to: thumbnail(item.id), options: .atomic)
    }
    var localID: String?
    do {
      try PHPhotoLibrary.shared().performChangesAndWait {
        let request = PHAssetCreationRequest.forAsset()
        let options = PHAssetResourceCreationOptions()
        options.originalFilename = name
        options.uniformTypeIdentifier = type.identifier
        request.addResource(
          with: type.conforms(to: .movie) ? .video : .photo, fileURL: path, options: options)
        localID = request.placeholderForCreatedAsset?.localIdentifier
        if let time { request.creationDate = time }
        if let fix { request.location = fix }
      }
    } catch {
      try? FileManager.default.removeItem(at: pending)
      try? FileManager.default.removeItem(at: thumbnail(item.id))
      throw error
    }
    receipt.assetID = localID
    // Preserve the receipt even if saving its optional Photos link fails.
    try? JSONEncoder().encode(receipt).write(to: pending, options: .atomic)
    try FileManager.default.moveItem(at: pending, to: saved)
    return receipt
  }
}
