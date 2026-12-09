// Note: asks AppPad for a new note-mode window (one Untitled tab, no file tree) by opening
// apppad://note, then quits. AppPad is launched first when it is not running.
import AppKit

let link = URL(string: "apppad://note")!
if !NSWorkspace.shared.open(link) {
    // No app handles apppad:// links: AppPad is not installed (or not registered yet).
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    app.activate(ignoringOtherApps: true)
    let alert = NSAlert()
    alert.messageText = "AppPad is not installed"
    alert.informativeText = "Note opens a new note window in AppPad. Install AppPad in /Applications, then try again."
    alert.runModal()
}
