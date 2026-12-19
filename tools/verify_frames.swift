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

    func rgb(_ x: Int, _ y: Int) -> [UInt8] {
        let i = 4 * (y * scale * width + x * scale)
        return Array(rgba[i..<(i+3)])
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
    // The demo has two features with two files each. Read their shared timer
    // on the right, then finish just the first feature via its batch action.
    let empty = Pixels(root, "marks-empty", points: width)
    let shared = Pixels(root, "marks-shared", points: width)
    let first = Pixels(root, "marks-first-complete", points: width)
    func checkInk(_ shot: Pixels, _ y: Int) -> Int {
        shot.ink(24..<33, (y-3)..<(y+3)).count
    }
    func expectEmpty(_ shot: Pixels, _ y: Int) {
        let center = (y-3)..<(y+3)
        precondition(!shot.ink(21..<24, center).isEmpty && !shot.ink(33..<36, center).isEmpty,
                     "\(name) missing checkbox outline at \(y)")
        precondition(checkInk(shot, y) == 0 && shot.rgb(28, y) == shot.rgb(19, y),
                     "\(name) unfinished feature has a mark or fill at \(y)")
    }
    for y in [187, 249] {
        expectEmpty(empty, y)
        expectEmpty(shared, y)
    }
    let file = (width-26)..<(width-16)
    precondition(empty.ink(file, 104..<110).isEmpty && shared.ink(file, 104..<110).count >= 4,
                 "\(name) shared file should be checked")
    // The batch confirmation banner moves both rows down 38 points.
    let fill = first.rgb(24, 187+38-3)
    precondition(checkInk(first, 187+38) >= 4 && fill[1] > fill[0] && fill[1] > fill[2],
                 "\(name) completed feature needs a checkmark on green")
    expectEmpty(first, 249+38)
    print("\(name) shared file checked, both boxes clear, then only the completed feature checked")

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
