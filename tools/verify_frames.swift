// Inspect only the synthetic frames produced by tools/test_frames.py.
// A text value and its clickable bounds can survive even when GPUI renders
// only an ellipsis. Check the *painted* text extents at either scale factor.
import CoreGraphics
import Foundation
import ImageIO

struct Pixels {
    let width: Int
    let height: Int
    let scale: Int
    let rgba: [UInt8]

    init(_ root: URL, _ name: String, points: Int) {
        let file = root.appendingPathComponent("\(name).png")
        guard let source = CGImageSourceCreateWithURL(file as CFURL, nil),
              let cg = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
            fatalError("Missing synthetic frame \(file.lastPathComponent)")
        }
        width = cg.width
        height = cg.height
        scale = width / points
        precondition(scale > 0 && scale * points == width)
        var bytes = [UInt8](repeating: 0, count: cg.width * cg.height * 4)
        bytes.withUnsafeMutableBytes { raw in
            let ctx = CGContext(data: raw.baseAddress, width: cg.width, height: cg.height,
                                bitsPerComponent: 8, bytesPerRow: cg.width * 4,
                                space: CGColorSpaceCreateDeviceRGB(),
                                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: cg.width, height: cg.height))
        }
        rgba = bytes
    }

    // Dark fixture. Ignore the background and thin separators.
    func ink(_ x: Range<Int>, _ y: Range<Int>) -> Set<Int> {
        precondition(x.lowerBound >= 0 && x.upperBound * scale <= width)
        precondition(y.lowerBound >= 0 && y.upperBound * scale <= height)
        var columns = Set<Int>()
        for py in (y.lowerBound * scale)..<(y.upperBound * scale) {
            for px in (x.lowerBound * scale)..<(x.upperBound * scale) {
                let i = 4 * (py * width + px)
                if rgba[i] > 110 && rgba[i+1] > 100 && rgba[i+2] > 110 {
                    columns.insert(px / scale)
                }
            }
        }
        return columns
    }
}

for (name, width, left, right) in [("standard", 1366, 213, 1078), ("compact", 920, 170, 693)] {
    let root = URL(fileURLWithPath: ".build/frames/\(name)", isDirectory: true)
    let focus = Pixels(root, "checkpoint", points: width)
    let search = Pixels(root, "workspace-search", points: width)
    let area = (left + 4)..<(right - 4)
    let labels = [
        ("checkpoint question", focus.ink(area, 102..<128), 90),
        ("result count", search.ink(area, 140..<164), 18),
        ("result location", search.ink(area, 178..<198), 80),
        ("matching code", search.ink(area, 199..<222), 110)
    ]
    for (label, columns, minimum) in labels {
        precondition(columns.count >= minimum, "\(name) \(label) appears clipped (\(columns.count) columns)")
    }
    let tree = (right+3)..<(width-36)
    let starts = [107, 133, 159, 185].map {
        search.ink(tree, ($0-8)..<($0+8)).min() ?? width
    }
    for (a, b) in zip(starts, starts.dropFirst()) {
        precondition((14...18).contains(b-a), "\(name) tree indent mismatch \(starts)")
    }
    print("\(name) four painted labels, nested folder locations \(starts) verified")
}
