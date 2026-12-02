import AppKit
import WebKit
import UniformTypeIdentifiers
import MarkdownCore

/// Exports one item to PDF (FEAT-0011), rendered like the Preview (light theme, front matter as a table,
/// images from the item's folder), in an offscreen web view so the visible preview isn't disturbed.
@MainActor
enum Exporter {
    private static var job: ExportJob?

    /// File › Export as PDF… (⇧⌘E): asks where to save, then writes the PDF.
    /// `path` is the item's Markdown file; nil means the selected tab.
    static func exportPDF(_ path: String? = nil, from wc: WorkspaceWindowController) {
        let ws = wc.workspace
        guard let path = path ?? ws.selected?.path, let window = wc.window else { NSSound.beep(); return }
        // An open item exports what's in the editor (saved or not); otherwise the file on disk.
        let text: String
        if let doc = ws.documentFor(path) {
            text = doc.text
        } else if let t = try? String(contentsOf: ws.url(for: path), encoding: .utf8) {
            text = t
        } else { NSSound.beep(); return }
        let info = parseFrontMatter(text: text)
        let title = Document.title(for: text, path: path)
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.pdf]
        panel.nameFieldStringValue = fileSafe([info.id, title].compactMap { $0 }.joined(separator: " ")) + ".pdf"
        panel.directoryURL = lastFolder ?? FileManager.default.urls(for: .desktopDirectory, in: .userDomainMask).first
        panel.message = "Export \(info.id ?? title) as a PDF."
        panel.beginSheetModal(for: window) { resp in
            guard resp == .OK, let url = panel.url else { return }
            lastFolder = url.deletingLastPathComponent()
            writePDF(text: text, path: path, from: wc, to: url) { ok in
                wc.flash(ok ? "Exported \(url.lastPathComponent)." : "Couldn't export the PDF.", isError: !ok)
            }
        }
    }

    private static var lastFolder: URL? {
        get { UserDefaults.standard.url(forKey: "export.lastFolder") }
        set { UserDefaults.standard.set(newValue, forKey: "export.lastFolder") }
    }

    /// Renders the item and saves it as a PDF at `url`. Calls `completion` with whether a file was written.
    static func writePDF(text: String, path: String, from wc: WorkspaceWindowController, to url: URL, completion: ((Bool) -> Void)? = nil) {
        guard let window = wc.window else { completion?(false); return }
        render(text: text, path: path, wc: wc) { job in
            let info = printInfo()
            info.jobDisposition = .save
            info.dictionary()[NSPrintInfo.AttributeKey.jobSavingURL] = url
            let op = job.webView.printOperation(with: info)
            op.showsPrintPanel = false
            op.showsProgressPanel = true
            op.view?.frame = NSRect(x: 0, y: 0, width: 800, height: 1000)
            op.runModal(for: window, delegate: nil, didRun: nil, contextInfo: nil)
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
                finish()
                completion?(FileManager.default.fileExists(atPath: url.path))
            }
        }
    }

    private static func printInfo() -> NSPrintInfo {
        let info = NSPrintInfo.shared.copy() as! NSPrintInfo
        info.horizontalPagination = .fit
        info.verticalPagination = .automatic
        info.isHorizontallyCentered = false
        info.isVerticallyCentered = false
        info.topMargin = 40
        info.bottomMargin = 40
        info.leftMargin = 40
        info.rightMargin = 40
        return info
    }

    private static func render(text: String, path: String, wc: WorkspaceWindowController, then: @escaping (ExportJob) -> Void) {
        let j = ExportJob()
        job = j
        var payload = wc.preview.payload(text: text, scrollLine: nil)
        let file = wc.workspace.url(for: path)
        payload.docDir = file.deletingLastPathComponent().absoluteString
        payload.noteFolder = (path as NSString).deletingLastPathComponent
        payload.theme = "light"
        payload.copyButtons = false
        // A PDF of an item always shows its id, status and approval.
        payload.showFrontMatter = true
        payload.openFrontMatter = true
        j.images.notesFolder = wc.workspace.rootURL
        j.load { [weak j] in
            guard let j else { return }
            guard let data = try? JSONEncoder().encode(payload), let obj = try? JSONSerialization.jsonObject(with: data) else { return }
            j.webView.callAsyncJavaScript("return await MD.renderAsync(p)", arguments: ["p": obj], in: nil, in: .page) { result in
                switch result {
                case .success: then(j)
                case .failure(let e):
                    NSAlert(error: e).runModal()
                    finish()
                }
            }
        }
    }

    private static func finish() {
        job?.close()
        job = nil
    }

    /// A title usable as a file name.
    static func fileSafe(_ title: String) -> String {
        let bad = CharacterSet(charactersIn: "/\\:?%*|\"<>").union(.controlCharacters)
        let cleaned = String(title.unicodeScalars.map { bad.contains($0) ? "-" : Character($0) }).trimmingCharacters(in: .whitespaces)
        return cleaned.isEmpty ? "Item" : String(cleaned.prefix(120))
    }
}

/// An offscreen web view that loads the preview page.
@MainActor
final class ExportJob: NSObject, WKNavigationDelegate {
    let webView: WKWebView
    let images: PreviewImageSchemeHandler
    private let window: NSWindow
    private var onLoad: (() -> Void)?

    override init() {
        let config = WKWebViewConfiguration()
        config.preferences.setValue(true, forKey: "allowFileAccessFromFileURLs")
        images = PreviewImageSchemeHandler.install(on: config)
        webView = WKWebView(frame: NSRect(x: 0, y: 0, width: 800, height: 1000), configuration: config)
        window = NSWindow(contentRect: NSRect(x: -10000, y: -10000, width: 800, height: 1000), styleMask: [.borderless], backing: .buffered, defer: false)
        super.init()
        window.contentView = webView
        PreviewController.disableOcclusionThrottling(webView)
        window.orderBack(nil)
        window.alphaValue = 0
        webView.navigationDelegate = self
    }

    func load(_ done: @escaping () -> Void) {
        onLoad = done
        webView.loadFileURL(PreviewController.resourcesURL.appendingPathComponent("index.html"), allowingReadAccessTo: URL(fileURLWithPath: "/"))
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        onLoad?()
        onLoad = nil
    }

    func close() {
        window.orderOut(nil)
    }
}
