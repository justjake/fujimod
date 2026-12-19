// Build a silent, captioned guide at phone PiP size. The movie is a build product.
import AppKit
import AVFoundation

let steps = [
  ("In Shortcuts, tap", "Add Shortcut"),
  ("Tap the shortcut title", "FugakuLink\nEnable Hotspot"),
  ("At the top right, tap", "Edit"),
  ("Tap the arrow", "Opened"),
  ("Turn on the switch", "Automation"),
  ("Return to the app", "Open Fujimod"),
]
let width = 960, height = 540
let output = URL(fileURLWithPath: CommandLine.arguments[1])
if FileManager.default.fileExists(atPath: output.path) {
  try FileManager.default.removeItem(at: output)
}
let writer = try AVAssetWriter(outputURL: output, fileType: .mp4)
let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
  AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: width, AVVideoHeightKey: height,
])
let frames = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
  kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
  kCVPixelBufferWidthKey as String: width, kCVPixelBufferHeightKey as String: height,
])
writer.add(input)
guard writer.startWriting() else { throw writer.error! }
writer.startSession(atSourceTime: .zero)

func draw(_ step: Int, in buffer: CVPixelBuffer) {
  CVPixelBufferLockBaseAddress(buffer, [])
  defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
  let context = CGContext(data: CVPixelBufferGetBaseAddress(buffer), width: width, height: height,
    bitsPerComponent: 8, bytesPerRow: CVPixelBufferGetBytesPerRow(buffer),
    space: CGColorSpaceCreateDeviceRGB(),
    bitmapInfo: CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue)!
  NSGraphicsContext.saveGraphicsState()
  defer { NSGraphicsContext.restoreGraphicsState() }
  NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
  func box(_ rect: CGRect, _ radius: CGFloat, _ color: NSColor) {
    color.setFill()
    NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
  }
  func title(_ text: String, _ size: CGFloat, _ y: CGFloat, _ x: CGFloat = 480) {
    let attrs: [NSAttributedString.Key: Any] = [
      .font: NSFont.systemFont(ofSize: size, weight: .semibold), .foregroundColor: NSColor.white,
    ]
    let extent = text.size(withAttributes: attrs)
    text.draw(at: CGPoint(x: x - extent.width / 2, y: y - extent.height / 2), withAttributes: attrs)
  }
  let blue = NSColor(srgbRed: 0.04, green: 0.45, blue: 0.98, alpha: 1)
  box(CGRect(x: 0, y: 0, width: width, height: height), 0, NSColor(white: 0.085, alpha: 1))
  for i in steps.indices {
    box(CGRect(x: 76 + i * 137, y: 469, width: 123, height: 16), 8,
        i <= step ? blue : NSColor(white: 0.29, alpha: 1))
  }
  title(steps[step].0, 66, 367)
  box(CGRect(x: 76, y: 60, width: 808, height: 227), 54, step == 4 ? .darkGray : blue)
  switch step {
  case 3:
    title(steps[step].1, 84, 175, 406)
    NSColor.white.setStroke()
    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 610, y: 205))
    arrow.line(to: NSPoint(x: 643, y: 173))
    arrow.line(to: NSPoint(x: 610, y: 141))
    arrow.lineWidth = 15
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    arrow.stroke()
  case 4:
    title(steps[step].1, 76, 175, 362)
    box(CGRect(x: 624, y: 113, width: 198, height: 120), 60, .systemGreen)
    box(CGRect(x: 712, y: 123, width: 100, height: 100), 50, .white)
  default:
    let lines = steps[step].1.components(separatedBy: "\n")
    for (index, line) in lines.enumerated() {
      title(line, 78, lines.count == 1 ? 175 : (index == 0 ? 222 : 129))
    }
  }
}

for step in steps.indices {
  var buffer: CVPixelBuffer?
  guard CVPixelBufferPoolCreatePixelBuffer(nil, frames.pixelBufferPool!, &buffer) == kCVReturnSuccess,
        let buffer else { fatalError("Could not create guide frame") }
  draw(step, in: buffer)
  for second in 0..<6 {
    while !input.isReadyForMoreMediaData {
      if let error = writer.error { throw error }
      Thread.sleep(forTimeInterval: 0.01)
    }
    let time = CMTime(value: Int64(step * 6 + second), timescale: 1)
    guard frames.append(buffer, withPresentationTime: time) else { throw writer.error! }
  }
}
input.markAsFinished()
let finished = DispatchSemaphore(value: 0)
writer.finishWriting { finished.signal() }
finished.wait()
if let error = writer.error { throw error }
