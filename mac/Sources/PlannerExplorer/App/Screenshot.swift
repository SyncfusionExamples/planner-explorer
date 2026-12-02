// SPDX-License-Identifier: Apache-2.0
import AppKit
import WebKit

/// `--screenshot <out.png>` (with `--ui-test --repo <path>`): opens the repo, optionally opens a file (`--open
/// <path>`), switches the mode (`--mode source|split|preview`), shows the assistant panel (`--assistant`), then
/// draws the window into a PNG and quits. Used for the README screenshots and to check the layout without UI
/// automation. The preview is drawn from WebKit's own snapshot, since web content isn't part of a view cache.
@MainActor
enum Screenshot {
    static var path: String? { value(after: "--screenshot") }
    static func value(after flag: String) -> String? {
        let a = CommandLine.arguments
        guard let i = a.firstIndex(of: flag), i + 1 < a.count else { return nil }
        return a[i + 1]
    }

    static func run(_ wc: WorkspaceWindowController) {
        guard let out = path, let window = wc.window else { return }
        window.setContentSize(NSSize(width: 1440, height: 900))
        window.center()
        let ws = wc.workspace
        if let folder = value(after: "--folder") { ws.selectedFolder = folder }
        if let open = value(after: "--open") { ws.open(open) }
        if CommandLine.arguments.contains("--attachments") { ws.selected?.showAttachments = true }
        if CommandLine.arguments.contains("--assistant") { ws.chatVisible = true }
        if let m = value(after: "--mode"), let mode = EditorMode(rawValue: m) { wc.setMode(mode) }
        if let prompt = value(after: "--ask") {
            ws.chat.draft = prompt
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) { ws.chat.send() }
        }
        let delay = Double(value(after: "--delay") ?? "") ?? 4.0
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { capture(window, wc: wc, to: out) }
    }

    private static func capture(_ window: NSWindow, wc: WorkspaceWindowController, to out: String) {
        guard let frameView = window.contentView?.superview else { exit(2) }
        let bounds = frameView.bounds
        guard let rep = frameView.bitmapImageRepForCachingDisplay(in: bounds) else { exit(2) }
        frameView.cacheDisplay(in: bounds, to: rep)
        let web = wc.preview.webView
        guard wc.workspace.mode.showsPreview, web.window != nil, !web.isHidden else { write(rep, to: out); return }
        web.takeSnapshot(with: nil) { image, _ in
            if let image, let ctx = NSGraphicsContext(bitmapImageRep: rep) {
                NSGraphicsContext.saveGraphicsState()
                NSGraphicsContext.current = ctx
                let r = web.convert(web.bounds, to: frameView)
                image.draw(in: r)
                NSGraphicsContext.restoreGraphicsState()
            }
            write(rep, to: out)
        }
    }

    private static func write(_ rep: NSBitmapImageRep, to out: String) {
        guard let data = rep.representation(using: .png, properties: [:]) else { exit(2) }
        do { try data.write(to: URL(fileURLWithPath: out)); print("Wrote \(out)"); exit(0) } catch { exit(2) }
    }
}
