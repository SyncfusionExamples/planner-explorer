import AppKit
import WebKit
import Quartz
import MarkdownCore

/// Read-only rendered preview (WKWebView + bundled markdown-it, KaTeX, Mermaid, highlight.js).
@MainActor
final class PreviewController: NSObject, WKScriptMessageHandler, WKNavigationDelegate, QLPreviewPanelDataSource {
    let webView: WKWebView
    weak var workspace: Workspace?
    private var ready = false
    private var pending: (() -> Void)?
    private(set) var lastTopLine = 0
    private var quickLookURL: URL?
    var onRendered: (() -> Void)?
    /// Called after each render with the number of Mermaid diagrams drawn as SVG (shown in the status bar).
    var onDiagramCount: ((Int) -> Void)?
    let images: PreviewImageSchemeHandler

    static var resourcesURL: URL { Bundle.main.resourceURL!.appendingPathComponent("preview", isDirectory: true) }

    override init() {
        let config = WKWebViewConfiguration()
        config.preferences.setValue(true, forKey: "allowFileAccessFromFileURLs")
        let controller = WKUserContentController()
        // Forward JS errors to the app log.
        controller.addUserScript(WKUserScript(source: """
            window.addEventListener('error', function (e) { try { window.webkit.messageHandlers.md.postMessage({type: 'jserror', message: String(e.message) + ' @' + e.filename + ':' + e.lineno}); } catch (_) {} });
            window.addEventListener('unhandledrejection', function (e) { try { window.webkit.messageHandlers.md.postMessage({type: 'jserror', message: 'unhandled: ' + String(e.reason)}); } catch (_) {} });
            """, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        config.userContentController = controller
        images = PreviewImageSchemeHandler.install(on: config)
        webView = WKWebView(frame: .zero, configuration: config)
        super.init()
        controller.add(WeakMessageHandler(self), name: "md")
        webView.navigationDelegate = self
        webView.setValue(false, forKey: "drawsBackground")
        Self.disableOcclusionThrottling(webView)
        #if DEBUG
        if webView.responds(to: Selector(("setInspectable:"))) { webView.isInspectable = true }
        #endif
        // Read access to the whole disk so relative and absolute local images render (the app is not sandboxed).
        webView.loadFileURL(Self.resourcesURL.appendingPathComponent("index.html"), allowingReadAccessTo: URL(fileURLWithPath: "/"))
    }

    /// Keeps WebKit painting when the window is covered by other windows (and for offscreen export).
    static func disableOcclusionThrottling(_ webView: WKWebView) {
        let sel = NSSelectorFromString("_setWindowOcclusionDetectionEnabled:")
        if webView.responds(to: sel) { webView.perform(sel, with: false) }
    }

    // MARK: Rendering

    struct Payload: Encodable {
        var text: String
        var docDir: String
        var wiki: [String: Bool]
        var theme: String
        var showFrontMatter: Bool
        var customCSS: String
        var scrollLine: Int?
        /// The note's folder relative to the notes folder ("" for the notes folder itself).
        var noteFolder: String
        var remoteImages: Bool
        /// Copy image buttons on local images (off for export and the clipboard).
        var copyButtons: Bool
        /// Show the front matter expanded (exports).
        var openFrontMatter = false
    }

    /// Images resolve against the item's own folder and must stay inside the repo.
    var repoRoot: URL? { workspace?.rootURL }

    static func theme(for appearance: NSAppearance?) -> String {
        switch AppSettings.shared.previewTheme {
        case "light": return "light"
        case "dark": return "dark"
        default:
            let app = appearance ?? NSApp.effectiveAppearance
            return app.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? "dark" : "light"
        }
    }

    func payload(text: String, scrollLine: Int?) -> Payload {
        var css = ""
        let path = AppSettings.shared.customCSSPath
        if !path.isEmpty { css = (try? String(contentsOfFile: (path as NSString).expandingTildeInPath, encoding: .utf8)) ?? "" }
        let docDir = workspace?.selected?.fileURL.deletingLastPathComponent()
        let folder = workspace?.selected.map { ($0.relativePath as NSString).deletingLastPathComponent } ?? ""
        return Payload(text: text, docDir: (docDir ?? AppPaths.support).absoluteString,
                       wiki: [:], theme: Self.theme(for: webView.effectiveAppearance), showFrontMatter: AppSettings.shared.showFrontMatter,
                       customCSS: css, scrollLine: scrollLine, noteFolder: folder,
                       remoteImages: AppSettings.shared.loadRemoteImages, copyButtons: true)
    }

    func render(text: String, scrollLine: Int?) {
        let p = payload(text: text, scrollLine: scrollLine)
        images.notesFolder = repoRoot
        run {
            guard let data = try? JSONEncoder().encode(p), let json = String(data: data, encoding: .utf8) else { return }
            self.webView.evaluateJavaScript("MD.render(\(json))") { _, error in
                if let error { NSLog("Preview render error: %@", String(describing: error)) }
            }
        }
    }

    func scrollToLine(_ line: Int) {
        run { self.webView.evaluateJavaScript("MD.scrollToLine(\(line), false)") }
    }

    func scrollToAnchor(_ anchor: String) {
        guard let data = try? JSONEncoder().encode(anchor), let s = String(data: data, encoding: .utf8) else { return }
        run { self.webView.evaluateJavaScript("MD.scrollToAnchor(\(s))") }
    }

    func topLine(_ completion: @escaping (Int) -> Void) {
        guard ready else { completion(lastTopLine); return }
        webView.evaluateJavaScript("MD.topLine()") { result, _ in
            completion((result as? Int) ?? (result as? NSNumber)?.intValue ?? self.lastTopLine)
        }
    }

    private func run(_ block: @escaping () -> Void) {
        if ready { block() } else { pending = block }
    }

    // MARK: Messages from JS

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let body = message.body as? [String: Any], let type = body["type"] as? String else { return }
        switch type {
        case "ready":
            ready = true
            pending?()
            pending = nil
        case "scroll":
            lastTopLine = body["line"] as? Int ?? lastTopLine
        case "rendered":
            onRendered?()
            webView.evaluateJavaScript("document.querySelectorAll('pre.mermaid svg, .svg-block svg').length") { [weak self] r, _ in
                self?.onDiagramCount?((r as? Int) ?? (r as? NSNumber)?.intValue ?? 0)
            }
        case "jserror":
            NSLog("Preview JS error: %@", body["message"] as? String ?? "?")
        case "link":
            handleLink(body["href"] as? String ?? "")
        case "task":
            if let line = body["line"] as? Int { toggleTask(line: line) }
        case "image":
            if let src = body["src"] as? String, let url = URL(string: src),
               let file = PreviewImageSchemeHandler.file(for: url, notesFolder: images.notesFolder) {
                quickLook(file)
            }
        case "copyImage":
            if let href = body["href"] as? String, let url = URL(string: href) {
                ImageClipboard.copy(link: url, notesFolder: images.notesFolder, status: workspace?.selected?.editor.status)
            }
        default: break
        }
    }

    /// A checkbox clicked in the preview toggles that task item in the note (an undoable edit).
    func toggleTask(line: Int) {
        guard let ws = workspace, let doc = ws.selected, !doc.inReview else { NSSound.beep(); return }
        let ed = doc.editor
        let r = ed.lineRange(line)
        guard NSMaxRange(r) <= ed.nsText.length else { return }
        let text = ed.nsText.substring(with: r).trimmingCharacters(in: .newlines)
        guard let box = EditorController.checkboxRange(in: text), ed.handleTodoClick(at: r.location + box.location + 1) else { NSSound.beep(); return }
        doc.save()
        ws.windowController?.renderPreview(scrollLine: lastTopLine)
    }

    private func handleLink(_ href: String) {
        guard !href.isEmpty else { return }
        if let url = URL(string: href), let scheme = url.scheme?.lowercased(), ["http", "https", "mailto", "ftp"].contains(scheme) {
            NSWorkspace.shared.open(url)
            return
        }
        guard let ws = workspace else { return }
        ws.windowController?.openRelativeLink(href, from: ws.selected)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        NSLog("Preview navigation failed: %@", error.localizedDescription)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        NSLog("Preview load failed: %@", error.localizedDescription)
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        // Fallback in case the DOMContentLoaded message was missed.
        webView.evaluateJavaScript("typeof MD") { result, _ in
            if (result as? String) == "object", !self.ready {
                self.ready = true
                self.pending?()
                self.pending = nil
            } else if (result as? String) != "object" {
                NSLog("Preview: MD object missing after load (%@)", String(describing: result))
            }
        }
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction, decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
        // Only allow loading our own page; everything else is handled through JS click messages.
        if navigationAction.navigationType == .other, navigationAction.request.url?.lastPathComponent == "index.html" {
            decisionHandler(.allow)
        } else if let url = navigationAction.request.url, url.scheme == PreviewImageSchemeHandler.copy {
            // Copy image links (also reached with scripts off).
            decisionHandler(.cancel)
            ImageClipboard.copy(link: url, notesFolder: images.notesFolder, status: workspace?.selected?.editor.status)
        } else if navigationAction.navigationType == .linkActivated, let url = navigationAction.request.url {
            decisionHandler(.cancel)
            if url.scheme == "http" || url.scheme == "https" { NSWorkspace.shared.open(url) }
        } else {
            decisionHandler(navigationAction.request.url?.isFileURL == true ? .allow : .cancel)
        }
    }

    // MARK: Quick Look

    func quickLook(_ url: URL) {
        quickLookURL = url
        guard let panel = QLPreviewPanel.shared() else { return }
        panel.dataSource = self
        panel.reloadData()
        panel.makeKeyAndOrderFront(nil)
    }

    nonisolated func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int { 1 }

    nonisolated func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! {
        MainActor.assumeIsolated { (quickLookURL ?? URL(fileURLWithPath: "/")) as NSURL }
    }
}

/// Avoids a retain cycle between WKUserContentController and its handler.
final class WeakMessageHandler: NSObject, WKScriptMessageHandler {
    weak var target: WKScriptMessageHandler?
    init(_ target: WKScriptMessageHandler) { self.target = target }
    func userContentController(_ c: WKUserContentController, didReceive message: WKScriptMessage) {
        target?.userContentController(c, didReceive: message)
    }
}
