// Run from the project root with `swift tools/dmg_background.swift` on macOS.
// Draws the Finder window backdrop that tools/dmg.py puts in the disk image,
// in the Fusion C language of the app icon: obsidian, titanium rims, monolines.
import AppKit

let root = URL(fileURLWithPath: #filePath).standardizedFileURL.deletingLastPathComponent().deletingLastPathComponent()
// Points, measured from the top left as Finder does. tools/dmg.py puts the two
// icons on `centers`, and Finder writes each name about 83 points below.
let size = NSSize(width: 660, height: 400)
let centers: [CGFloat] = [180, 480]
let row: CGFloat = 148
let label = row + 83

func color(_ hex: Int, _ alpha: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255,
            blue: CGFloat(hex & 255) / 255, alpha: alpha)
}
// AppKit draws from the bottom left.
func point(_ x: CGFloat, _ top: CGFloat) -> NSPoint { NSPoint(x: x, y: size.height - top) }
func sheet(_ x: CGFloat, _ top: CGFloat, inset: CGFloat = 0) -> NSBezierPath {
    NSBezierPath(roundedRect: NSRect(x: x - 88, y: size.height - top - 198, width: 176, height: 198)
                     .insetBy(dx: inset, dy: inset), xRadius: 40 - inset, yRadius: 40 - inset)
}
func line(_ from: NSPoint, _ to: NSPoint, _ width: CGFloat, _ stroke: NSColor) {
    let path = NSBezierPath()
    path.move(to: from)
    path.line(to: to)
    path.lineWidth = width
    path.lineCapStyle = .round
    stroke.setStroke()
    path.stroke()
}

// Rendered at 2x. Finder reads the 144 dpi tag and keeps the picture at window size.
guard let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size.width) * 2,
                                    pixelsHigh: Int(size.height) * 2, bitsPerSample: 8,
                                    samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                    colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0),
      let canvas = NSGraphicsContext(bitmapImageRep: bitmap) else {
    throw CocoaError(.fileWriteUnknown)
}
bitmap.size = size
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = canvas
let retina = NSAffineTransform()
retina.scale(by: 2)
retina.concat()

// The obsidian plate of the icon.
NSGradient(colors: [color(0x171B22), color(0x101319), color(0x0B0D12)])!
    .draw(in: NSRect(origin: .zero, size: size), angle: -82)

for x in centers {
    // The rear wireframe sheet, open where the front plate covers it.
    let ghost = sheet(x - 13, 46)
    ghost.lineWidth = 2
    color(0x535D70).setStroke()
    ghost.stroke()
    // Finder paints names black in light mode and white in dark mode, and the
    // picture cannot follow. A mid-tone titanium plate keeps both readable.
    NSGraphicsContext.saveGraphicsState()
    let lift = NSShadow()
    lift.shadowColor = color(0x05070B, 0.5)
    lift.shadowOffset = NSSize(width: 0, height: -5)
    lift.shadowBlurRadius = 12
    lift.set()
    color(0x101319).setFill()
    sheet(x, 59).fill()
    NSGraphicsContext.restoreGraphicsState()
    NSGradient(colors: [color(0xC8CFD8), color(0x7B8494), color(0x9BA4B2)])!.draw(in: sheet(x, 59), angle: -90)
    NSGradient(starting: color(0x757E8E), ending: color(0x69727F))!.draw(in: sheet(x, 59, inset: 1.5), angle: -90)
}

// The warm gold reading slash, here pointing at the drop target, with two
// of the short coordinate ticks beneath it.
let arrow = NSBezierPath()
arrow.move(to: point(304, row))
arrow.line(to: point(356, row))
arrow.move(to: point(342, row - 14))
arrow.line(to: point(356, row))
arrow.line(to: point(342, row + 14))
arrow.lineWidth = 4
arrow.lineCapStyle = .round
arrow.lineJoinStyle = .round
color(0xDFB05C).setStroke()
arrow.stroke()
line(point(304, row + 26), point(322, row + 26), 2, color(0x5A6478))
line(point(332, row + 26), point(342, row + 26), 2, color(0x5A6478))

func caption(_ text: String, top: CGFloat, font: NSFont, ink: NSColor) {
    let words = NSAttributedString(string: text, attributes: [.font: font, .foregroundColor: ink, .kern: 0.4])
    let box = words.size()
    words.draw(at: point((size.width - box.width) / 2, top + box.height))
}
caption("拖到「应用程序」文件夹，完成安装", top: 292, font: .systemFont(ofSize: 15, weight: .medium), ink: color(0xF5F7FB))
caption("Drag ProUse to Applications to install", top: 317, font: .systemFont(ofSize: 12), ink: color(0x9BA4B2))
NSGraphicsContext.restoreGraphicsState()

// Guard the reason for the plates: both name colors keep at least 3.8:1.
func channel(_ value: CGFloat) -> CGFloat { value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4) }
for x in centers {
    for offset in [-40, 0, 40] as [CGFloat] {
        guard let pixel = bitmap.colorAt(x: Int(x + offset) * 2, y: Int(label) * 2) else {
            throw CocoaError(.fileReadCorruptFile)
        }
        let light = 0.2126 * channel(pixel.redComponent) + 0.7152 * channel(pixel.greenComponent)
            + 0.0722 * channel(pixel.blueComponent)
        guard (light + 0.05) / 0.05 >= 3.8, 1.05 / (light + 0.05) >= 3.8 else {
            fatalError("Finder names would be hard to read on this backdrop")
        }
    }
}
guard let bytes = bitmap.representation(using: .png, properties: [:]) else {
    throw CocoaError(.fileWriteUnknown)
}
try bytes.write(to: root.appendingPathComponent("assets/dmg-background.png"), options: .atomic)
