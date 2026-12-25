// Draws the app icon: swift tools/icon.swift OUT.iconset, then iconutil -c icns OUT.iconset
import AppKit

let folder = CommandLine.arguments[1]
try! FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
for (points, scale) in [(16, 1), (16, 2), (32, 1), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2)] {
    let size = CGFloat(points * scale)
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: Int(size), pixelsHigh: Int(size), bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    let context = NSGraphicsContext.current!.cgContext
    context.scaleBy(x: size / 1024, y: size / 1024)
    context.setShadow(offset: CGSize(width: 0, height: -10 * size / 1024), blur: 24 * size / 1024,
                      color: NSColor.black.withAlphaComponent(0.25).cgColor)
    NSColor.white.setFill()
    NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 185, yRadius: 185).fill()
    context.setShadow(offset: .zero, blur: 0, color: nil)
    // The same arrow that lands on buttons.
    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 735, y: 270))
    arrow.curve(to: NSPoint(x: 330, y: 700), controlPoint1: NSPoint(x: 690, y: 500), controlPoint2: NSPoint(x: 540, y: 640))
    arrow.move(to: NSPoint(x: 345, y: 480))
    arrow.line(to: NSPoint(x: 330, y: 700))
    arrow.line(to: NSPoint(x: 545, y: 755))
    arrow.lineWidth = 78
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    NSColor(srgbRed: 1, green: 0.33, blue: 0.12, alpha: 1).setStroke()
    arrow.stroke()
    let name = "icon_\(points)x\(points)" + (scale == 2 ? "@2x" : "") + ".png"
    try! bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: folder + "/" + name))
}
