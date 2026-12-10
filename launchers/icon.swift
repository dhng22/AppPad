// Draws a launcher's icon as a 1024×1024 PNG: `icon note <out.png>` is ruled lines on a sheet of
// white paper (Note), `icon git <out.png>` the Git logo in black on the same white sheet (Git).
// The sheet follows the macOS icon grid: an 824-point rounded square with a soft shadow.
import AppKit

let size = 1024
let arguments = CommandLine.arguments
guard arguments.count == 3, ["note", "git"].contains(arguments[1]),
      let rep = NSBitmapImageRep(
          bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8,
          samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
          bytesPerRow: 0, bitsPerPixel: 0),
      let context = NSGraphicsContext(bitmapImageRep: rep)
else {
    FileHandle.standardError.write("usage: icon note|git <out.png>\n".data(using: .utf8)!)
    exit(1)
}
let kind = arguments[1]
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

if kind == "note" {
    // Ruled lines, edge to edge, under a blank header like notebook paper.
    let spacing: CGFloat = 82
    let first = sheet.maxY - 250
    cg.setFillColor(color(150, 184, 228, 1))
    var y = first
    while y > sheet.minY + 110 {
        cg.fill(CGRect(x: sheet.minX, y: y - 3.5, width: sheet.width, height: 7))
        y -= spacing
    }
} else {
    // The Git logo (by Jason Long, CC BY 3.0) in a 97-unit box, drawn black in the middle.
    let logo = """
        M92.71,44.408L52.591,4.291c-2.31-2.311-6.057-2.311-8.369,0l-8.33,8.332L46.459,23.19 \
        c2.456-0.83,5.272-0.273,7.229,1.685c1.969,1.97,2.521,4.81,1.67,7.275l10.186,10.185 \
        c2.465-0.85,5.307-0.3,7.275,1.671c2.75,2.75,2.75,7.206,0,9.958c-2.752,2.751-7.208,2.751-9.961,0 \
        c-2.068-2.07-2.58-5.11-1.531-7.658l-9.5-9.499v24.997c0.67,0.332,1.303,0.774,1.861,1.332 \
        c2.75,2.75,2.75,7.206,0,9.959c-2.75,2.749-7.209,2.749-9.957,0c-2.75-2.754-2.75-7.21,0-9.959 \
        c0.68-0.679,1.467-1.193,2.307-1.537V36.369c-0.84-0.344-1.625-0.853-2.307-1.537 \
        c-2.083-2.082-2.584-5.14-1.516-7.698L31.798,16.715L4.288,44.222c-2.311,2.313-2.311,6.06,0,8.371 \
        l40.121,40.118c2.31,2.311,6.056,2.311,8.369,0L92.71,52.779C95.021,50.468,95.021,46.719,92.71,44.408z
        """
    let side: CGFloat = 540
    let scale = side / 97
    // SVG's y axis points down: flip it, and centre the 97-unit box on the sheet.
    let transform = CGAffineTransform(
        a: scale, b: 0, c: 0, d: -scale,
        tx: sheet.midX - side / 2, ty: sheet.midY + side / 2)
    let shape = CGMutablePath()
    var current = CGPoint.zero
    var start = CGPoint.zero
    var command: Character = "M"
    var numbers: [CGFloat] = []
    // Splits the path into commands and their numbers ("-" also starts a number).
    var tokens: [String] = []
    var number = ""
    for ch in logo {
        if ch.isLetter && ch != "e" {
            if !number.isEmpty { tokens.append(number); number = "" }
            tokens.append(String(ch))
        } else if ch == "," || ch == " " || ch == "\n" {
            if !number.isEmpty { tokens.append(number); number = "" }
        } else if ch == "-" && !number.isEmpty {
            tokens.append(number); number = "-"
        } else {
            number.append(ch)
        }
    }
    if !number.isEmpty { tokens.append(number) }
    func run(_ command: Character, _ n: [CGFloat]) {
        let relative = command.isLowercase
        let base = relative ? current : .zero
        switch Character(command.uppercased()) {
        case "M":
            current = CGPoint(x: base.x + n[0], y: base.y + n[1]); start = current
            shape.move(to: current, transform: transform)
        case "L":
            current = CGPoint(x: base.x + n[0], y: base.y + n[1])
            shape.addLine(to: current, transform: transform)
        case "V":
            current = CGPoint(x: current.x, y: (relative ? current.y : 0) + n[0])
            shape.addLine(to: current, transform: transform)
        case "H":
            current = CGPoint(x: (relative ? current.x : 0) + n[0], y: current.y)
            shape.addLine(to: current, transform: transform)
        case "C":
            let c1 = CGPoint(x: base.x + n[0], y: base.y + n[1])
            let c2 = CGPoint(x: base.x + n[2], y: base.y + n[3])
            current = CGPoint(x: base.x + n[4], y: base.y + n[5])
            shape.addCurve(to: current, control1: c1, control2: c2, transform: transform)
        case "Z":
            shape.closeSubpath(); current = start
        default:
            break
        }
    }
    let arity: [Character: Int] = ["M": 2, "L": 2, "V": 1, "H": 1, "C": 6, "Z": 0]
    for token in tokens {
        if let ch = token.first, ch.isLetter {
            command = ch
            if Character(ch.uppercased()) == "Z" { run(ch, []) }
            continue
        }
        numbers.append(CGFloat(Double(token)!))
        let need = arity[Character(command.uppercased())]!
        if numbers.count == need { run(command, numbers); numbers = [] }
    }
    cg.addPath(shape)
    cg.setFillColor(color(24, 24, 24, 1))
    cg.fillPath()
}
cg.restoreGState()

// A hairline edge so the sheet stays visible on light backgrounds.
cg.addPath(path)
cg.setStrokeColor(color(0, 0, 0, 0.10))
cg.setLineWidth(3)
cg.strokePath()

NSGraphicsContext.current = nil
guard let png = rep.representation(using: .png, properties: [:]) else { exit(1) }
try png.write(to: URL(fileURLWithPath: arguments[2]))
