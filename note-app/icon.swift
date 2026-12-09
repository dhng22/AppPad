// Draws Note's icon, ruled lines on a sheet of white paper, as a 1024×1024 PNG at the path given.
// The sheet follows the macOS icon grid: an 824-point rounded square with a soft shadow.
import AppKit

let size = 1024
guard CommandLine.arguments.count == 2,
      let rep = NSBitmapImageRep(
          bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8,
          samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
          bytesPerRow: 0, bitsPerPixel: 0),
      let context = NSGraphicsContext(bitmapImageRep: rep)
else {
    FileHandle.standardError.write("usage: icon <out.png>\n".data(using: .utf8)!)
    exit(1)
}
NSGraphicsContext.current = context
let cg = context.cgContext
let color = { (r: CGFloat, g: CGFloat, b: CGFloat, a: CGFloat) in
    CGColor(srgbRed: r / 255, green: g / 255, blue: b / 255, alpha: a)
}

// The sheet: white, a little warmer at the bottom, with a shadow below it.
let sheet = CGRect(x: 100, y: 100, width: 824, height: 824)
let path = CGPath(roundedRect: sheet, cornerWidth: 185, cornerHeight: 185, transform: nil)
cg.saveGState()
cg.setShadow(offset: CGSize(width: 0, height: -12), blur: 30, color: color(0, 0, 0, 0.28))
cg.addPath(path)
cg.setFillColor(color(255, 255, 255, 1))
cg.fillPath()
cg.restoreGState()

cg.saveGState()
cg.addPath(path)
cg.clip()
let gradient = CGGradient(
    colorsSpace: CGColorSpace(name: CGColorSpace.sRGB),
    colors: [color(255, 255, 255, 1), color(246, 245, 241, 1)] as CFArray,
    locations: [0, 1])!
cg.drawLinearGradient(
    gradient, start: CGPoint(x: 0, y: sheet.maxY), end: CGPoint(x: 0, y: sheet.minY), options: [])

// Ruled lines, edge to edge, under a blank header like notebook paper.
let spacing: CGFloat = 82
let first = sheet.maxY - 250
cg.setFillColor(color(150, 184, 228, 1))
var y = first
while y > sheet.minY + 110 {
    cg.fill(CGRect(x: sheet.minX, y: y - 3.5, width: sheet.width, height: 7))
    y -= spacing
}
cg.restoreGState()

// A hairline edge so the sheet stays visible on light backgrounds.
cg.addPath(path)
cg.setStrokeColor(color(0, 0, 0, 0.10))
cg.setLineWidth(3)
cg.strokePath()

NSGraphicsContext.current = nil
guard let png = rep.representation(using: .png, properties: [:]) else { exit(1) }
try png.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
