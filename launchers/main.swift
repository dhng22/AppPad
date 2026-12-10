// A launcher for one of AppPad's window modes: it opens the apppad:// link named by the
// APLink key of its Info.plist (apppad://note for Note, apppad://git for Git), then quits.
// AppPad is launched first when it is not running.
import AppKit

let info = Bundle.main.infoDictionary ?? [:]
let name = info["CFBundleName"] as? String ?? "This app"
guard let text = info["APLink"] as? String, let link = URL(string: text) else {
    FileHandle.standardError.write("\(name): no APLink in Info.plist\n".data(using: .utf8)!)
    exit(1)
}
if !NSWorkspace.shared.open(link) {
    // No app handles apppad:// links: AppPad is not installed (or not registered yet).
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    app.activate(ignoringOtherApps: true)
    let alert = NSAlert()
    alert.messageText = "AppPad is not installed"
    alert.informativeText = "\(name) opens a window in AppPad. Install AppPad in /Applications, then try again."
    alert.runModal()
}
