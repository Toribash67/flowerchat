// Draws the app's icon at every size Finder and the Dock ask for.
//
//   icon PICTURE.png FOLDER.iconset
//
// The picture fills its square. An icon on a Mac does not: of 1024 pixels
// it keeps to the 824 in the middle, in a square with rounded corners, and
// leaves the rest clear. Drawn edge to edge, ours would stand larger than
// every icon beside it. macOS 27 fits an icon into that shape itself, and
// showed this one the same with the margin and without; the versions
// before 26 show what they are given, and were not at hand to try.

import AppKit

let picture = NSImage(contentsOfFile: CommandLine.arguments[1])!
let folder = CommandLine.arguments[2]

for points in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let side = points * scale
        let drawn = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: side, pixelsHigh: side,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: drawn)
        NSGraphicsContext.current!.imageInterpolation = .high
        let inner = CGFloat(side) * 824 / 1024
        let margin = (CGFloat(side) - inner) / 2
        let shape = NSRect(x: margin, y: margin, width: inner, height: inner)
        // The corners Apple's own template has.
        let corner = inner * 0.2237
        NSBezierPath(roundedRect: shape, xRadius: corner, yRadius: corner).addClip()
        picture.draw(in: shape, from: .zero, operation: .copy, fraction: 1)
        NSGraphicsContext.restoreGraphicsState()

        let name = scale == 1 ? "icon_\(points)x\(points).png" : "icon_\(points)x\(points)@2x.png"
        let file = URL(fileURLWithPath: folder).appendingPathComponent(name)
        try! drawn.representation(using: .png, properties: [:])!.write(to: file)
    }
}
