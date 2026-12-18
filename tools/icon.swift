// Run from the project root with `swift tools/icon.swift` on macOS.
// The approved Fusion C SVG is the single source for the Dock and in-app marks.
import AppKit

let fm = FileManager.default
let root = URL(fileURLWithPath: #filePath).standardizedFileURL.deletingLastPathComponent().deletingLastPathComponent()
let stage = fm.temporaryDirectory.appendingPathComponent("prouse-art-\(UUID().uuidString)", isDirectory: true)
let directory = stage.appendingPathComponent("ProUse.iconset", isDirectory: true)
defer { try? fm.removeItem(at: stage) }
let assets = root.appendingPathComponent("assets", isDirectory: true)
let source = try String(contentsOf: root.appendingPathComponent("docs/prouse/ui/prouse-icon.svg"),
                        encoding: .utf8)
try fm.createDirectory(at: directory, withIntermediateDirectories: true)
try fm.createDirectory(at: assets, withIntermediateDirectories: true)

func png(_ edge: Int) throws -> Data {
    var svg = source
    if edge <= 64 {
        // Preserve the mark at Finder list sizes. The ticks are sub-pixel here.
        svg = svg.replacingOccurrences(of: ##"<line [^>]*stroke="#5A6478"[^>]*/>"##,
                                       with: "", options: .regularExpression)
        for weight in ["10.81", "12.43", "12.97"] {
            let adjusted = max(Double(weight)!, (edge < 32 ? 0.72 : 0.94) * 1024.0 / Double(edge))
            svg = svg.replacingOccurrences(of: "stroke-width=\"\(weight)\"",
                                            with: "stroke-width=\"\(adjusted)\"")
        }
    }
    let rect = NSRect(x: 0, y: 0, width: edge, height: edge)
    guard let artwork = NSImage(data: Data(svg.utf8)),
          let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: edge, pixelsHigh: edge,
                                        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                                        isPlanar: false, colorSpaceName: .deviceRGB,
                                        bytesPerRow: 0, bitsPerPixel: 0),
          let canvas = NSGraphicsContext(bitmapImageRep: bitmap) else {
        throw CocoaError(.fileReadCorruptFile)
    }
    bitmap.size = rect.size
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = canvas
    canvas.imageInterpolation = .high
    canvas.cgContext.clear(rect)
    artwork.draw(in: rect, from: .zero, operation: .copy, fraction: 1)
    NSGraphicsContext.restoreGraphicsState()
    guard let bytes = bitmap.representation(using: .png, properties: [:]) else {
        throw CocoaError(.fileWriteUnknown)
    }
    return bytes
}

for size in [16, 32, 128, 256, 512] {
    for factor in [1, 2] {
        let suffix = factor == 2 ? "@2x" : ""
        let name = "icon_\(size)x\(size)\(suffix).png"
        let bytes = try png(size * factor)
        try bytes.write(to: directory.appendingPathComponent(name), options: .atomic)
    }
}
let tool = Process()
tool.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
tool.arguments = ["-c", "icns", directory.path, "-o", stage.appendingPathComponent("ProUse.icns").path]
try tool.run()
tool.waitUntilExit()
guard tool.terminationStatus == 0 else { throw CocoaError(.fileWriteUnknown) }
let icns = try Data(contentsOf: stage.appendingPathComponent("ProUse.icns"))
let logo = try Data(contentsOf: directory.appendingPathComponent("icon_128x128@2x.png"))
try icns.write(to: assets.appendingPathComponent("ProUse.icns"), options: .atomic)
try logo.write(to: assets.appendingPathComponent("ProUse.png"), options: .atomic)
