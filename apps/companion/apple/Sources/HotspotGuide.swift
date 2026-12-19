#if os(iOS)
import AVKit
import SwiftUI

/// Start the handoff only after the floating guide is visible.
struct HotspotGuide: UIViewRepresentable {
  static var available: Bool {
    AVPictureInPictureController.isPictureInPictureSupported() && movie != nil
  }

  static let movie = Bundle.main.url(forResource: "HotspotGuide", withExtension: "mp4")
  let onStart: () -> Void
  let onStop: () -> Void

  func makeUIView(context: Context) -> PlayerView {
    let view = PlayerView()
    if let movie = Self.movie {
      view.play(movie: movie, onStart: onStart, onStop: onStop)
    }
    return view
  }

  func updateUIView(_ view: PlayerView, context: Context) {}

  static func dismantleUIView(_ view: PlayerView, coordinator: ()) {
    view.stop()
  }

  final class PlayerView: UIView, AVPictureInPictureControllerDelegate {
    override class var layerClass: AnyClass { AVPlayerLayer.self }
    private var playerLayer: AVPlayerLayer { layer as! AVPlayerLayer }
    private var controller: AVPictureInPictureController?
    private var readiness: NSKeyValueObservation?
    private var timeout: Task<Void, Never>?
    private var onStart: (() -> Void)?
    private var onStop: (() -> Void)?

    func play(movie: URL, onStart: @escaping () -> Void, onStop: @escaping () -> Void) {
      self.onStart = onStart
      self.onStop = onStop
      let audio = AVAudioSession.sharedInstance()
      do {
        try audio.setCategory(.playback, mode: .moviePlayback, options: .mixWithOthers)
        try audio.setActive(true)
      } catch {
        Task { onStop() }
        return
      }
      playerLayer.player = AVPlayer(url: movie)
      controller = AVPictureInPictureController(playerLayer: playerLayer)
      controller?.delegate = self
      timeout = Task {
        try? await Task.sleep(for: .seconds(5))
        if !Task.isCancelled { onStop() }
      }
      readiness = controller?.observe(\.isPictureInPicturePossible, options: [.initial, .new]) {
        [weak self] _, change in
        guard change.newValue == true else { return }
        Task { @MainActor in
          guard let self, self.readiness != nil else { return }
          self.readiness = nil
          self.controller?.startPictureInPicture()
        }
      }
      playerLayer.player?.play()
    }

    func stop() {
      timeout?.cancel()
      readiness = nil
      controller?.delegate = nil
      controller?.stopPictureInPicture()
      playerLayer.player?.pause()
      playerLayer.player = nil
      try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    func pictureInPictureControllerDidStartPictureInPicture(_ controller: AVPictureInPictureController) {
      timeout?.cancel()
      onStart?()
    }

    func pictureInPictureController(_ controller: AVPictureInPictureController,
      failedToStartPictureInPictureWithError error: Error) {
      onStop?()
    }

    func pictureInPictureControllerDidStopPictureInPicture(_ controller: AVPictureInPictureController) {
      onStop?()
    }
  }
}
#endif
