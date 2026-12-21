// Draws assets/swper.icns: a dark screen with a green prompt and cursor.
import AppKit
let sizes = [16, 32, 64, 128, 256, 512, 1024]
let dir = URL(fileURLWithPath: CommandLine.arguments[1])
try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
for s in sizes {
    let f = CGFloat(s)
    let img = NSImage(size: NSSize(width: f, height: f))
    img.lockFocus()
    let inset = f * 0.09
    let r = NSRect(x: inset, y: inset, width: f - 2 * inset, height: f - 2 * inset)
    NSColor(calibratedRed: 0.93, green: 0.89, blue: 0.81, alpha: 1).setFill()
    NSBezierPath(roundedRect: r, xRadius: f * 0.18, yRadius: f * 0.18).fill()
    let scr = r.insetBy(dx: f * 0.08, dy: f * 0.10)
    NSColor(calibratedRed: 0.10, green: 0.11, blue: 0.10, alpha: 1).setFill()
    NSBezierPath(roundedRect: scr, xRadius: f * 0.07, yRadius: f * 0.07).fill()
    let green = NSColor(calibratedRed: 0.37, green: 0.80, blue: 0.50, alpha: 1)
    let font = NSFont.monospacedSystemFont(ofSize: f * 0.30, weight: .bold)
    (">" as NSString).draw(at: NSPoint(x: scr.minX + f * 0.07, y: scr.midY - f * 0.19), withAttributes: [.font: font, .foregroundColor: green])
    green.setFill()
    NSRect(x: scr.minX + f * 0.30, y: scr.midY - f * 0.12, width: f * 0.14, height: f * 0.25).fill()
    img.unlockFocus()
    let rep = NSBitmapImageRep(data: img.tiffRepresentation!)!
    let png = rep.representation(using: .png, properties: [:])!
    if s <= 512 { try! png.write(to: dir.appendingPathComponent("icon_\(s)x\(s).png")) }
    if s >= 32 { try! png.write(to: dir.appendingPathComponent("icon_\(s/2)x\(s/2)@2x.png")) }
}
