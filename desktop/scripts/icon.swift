import AppKit

let directory = URL(fileURLWithPath: CommandLine.arguments[1])
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let n = size * scale
        let image = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: n, pixelsHigh: n, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)!
        let context = NSGraphicsContext.current!.cgContext
        let factor = CGFloat(n) / 1024
        context.scaleBy(x: factor, y: factor)
        let tile = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 188, yRadius: 188)
        NSGradient(starting: NSColor(srgbRed: 0.19, green: 0.12, blue: 0.57, alpha: 1), ending: NSColor(srgbRed: 0.44, green: 0.44, blue: 1, alpha: 1))!.draw(in: tile, angle: 65)
        NSColor.white.setStroke()
        let phone = NSBezierPath(roundedRect: NSRect(x: 332, y: 221, width: 360, height: 582), xRadius: 72, yRadius: 72)
        phone.lineWidth = 45
        phone.stroke()
        let arrow = NSBezierPath()
        arrow.lineWidth = 47
        arrow.lineCapStyle = .round
        arrow.lineJoinStyle = .round
        arrow.move(to: NSPoint(x: 512, y: 649))
        arrow.line(to: NSPoint(x: 512, y: 433))
        arrow.move(to: NSPoint(x: 421, y: 518))
        arrow.line(to: NSPoint(x: 512, y: 425))
        arrow.line(to: NSPoint(x: 603, y: 518))
        arrow.move(to: NSPoint(x: 472, y: 310))
        arrow.line(to: NSPoint(x: 552, y: 310))
        arrow.stroke()
        NSGraphicsContext.restoreGraphicsState()
        let name = "icon_\(size)x\(size)\(scale == 2 ? "@2x" : "").png"
        try image.representation(using: .png, properties: [:])!.write(to: directory.appendingPathComponent(name))
    }
}
