import AppKit

// Rasterize the upstream vector icon into the standard macOS icon set.
let svg = try String(contentsOfFile: "../packaging/space-penguin.svg", encoding: .utf8)
for n in [16, 32, 128, 256, 512] {
  for scale in [1, 2] {
    let size = n * scale
    let vector = svg.replacingOccurrences(
      of: "viewBox=", with: "width=\"\(size)\" height=\"\(size)\" viewBox=")
    guard let icon = NSImage(data: Data(vector.utf8)),
      let bits = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0), let ctx = NSGraphicsContext(bitmapImageRep: bits)
    else { fatalError("invalid icon") }
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = ctx
    icon.draw(in: NSRect(x: 0, y: 0, width: size, height: size))
    NSGraphicsContext.restoreGraphicsState()
    let name = "icon_\(n)x\(n)" + (scale == 2 ? "@2x" : "") + ".png"
    try bits.representation(using: .png, properties: [:])!.write(
      to: URL(fileURLWithPath: "build/AppIcon.iconset/" + name))
  }
}
