import AppKit
import WebKit
import UniformTypeIdentifiers
import MarkdownCore

/// Serves images to the preview through app-owned URL schemes, so the page's CSP can allow only these:
/// - `mdraft-asset://local/<path>`: an image inside the open repo (path relative to the repo root). Nothing else on disk is served.
/// - `mdraft-remote://fetch/<percent-encoded URL>`: a web image, fetched only while "Load remote images" is on.
/// `mdraft-image://copy/<path>` is the Copy image link; it is handled by the navigation delegate and never loads.
@MainActor
final class PreviewImageSchemeHandler: NSObject, WKURLSchemeHandler {
    static let asset = "mdraft-asset"
    static let remote = "mdraft-remote"
    static let copy = "mdraft-image"

    /// The repo root; every local image the preview loads must be inside it.
    var notesFolder: URL?
    private var stopped = Set<ObjectIdentifier>()
    private static let session = URLSession(configuration: .ephemeral)

    static func install(on config: WKWebViewConfiguration) -> PreviewImageSchemeHandler {
        let handler = PreviewImageSchemeHandler()
        config.setURLSchemeHandler(handler, forURLScheme: asset)
        config.setURLSchemeHandler(handler, forURLScheme: remote)
        config.websiteDataStore = .nonPersistent()
        return handler
    }

    /// The checked file for an asset or copy URL: host `local`/`copy`, no query or fragment, and a path
    /// resolved inside the repo root (`notesFolder`), and nothing else.
    static func file(for url: URL, notesFolder: URL?) -> URL? {
        guard let notesFolder, url.scheme == asset || url.scheme == copy, url.host == (url.scheme == asset ? "local" : "copy"),
              url.query == nil, url.fragment == nil else { return nil }
        let rel = String(url.path(percentEncoded: false).drop { $0 == "/" })
        return PreviewImagePath.resolve(rel, notesFolder: notesFolder)
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard let url = task.request.url else { return fail(task, "no URL") }
        if url.scheme == Self.remote {
            return fetchRemote(url, task)
        }
        guard let file = Self.file(for: url, notesFolder: notesFolder) else { return fail(task, "outside the notes folder: \(url.absoluteString)") }
        guard let data = try? Data(contentsOf: file, options: .mappedIfSafe) else { return fail(task, "can't read \(file.path)") }
        respond(task, url: url, data: data)
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
        stopped.insert(ObjectIdentifier(task))
    }

    private func fetchRemote(_ url: URL, _ task: any WKURLSchemeTask) {
        guard AppSettings.shared.loadRemoteImages, url.host == "fetch", url.query == nil, url.fragment == nil,
              let raw = String(url.path(percentEncoded: true).drop { $0 == "/" }).removingPercentEncoding,
              let remote = URL(string: raw), ["http", "https"].contains(remote.scheme?.lowercased() ?? "") else {
            return fail(task, "remote images are off")
        }
        Self.session.dataTask(with: remote) { data, _, error in
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                guard let data, error == nil else { return self.fail(task, "download failed: \(error?.localizedDescription ?? "?")") }
                self.respond(task, url: url, data: data)
            }
        }.resume()
    }

    /// Responds with the MIME type sniffed from the bytes; anything that isn't an image fails.
    private func respond(_ task: any WKURLSchemeTask, url: URL, data: Data) {
        guard !stopped.contains(ObjectIdentifier(task)) else { return }
        guard let sniffed = ImageIngest.sniff(data) else { return fail(task, "not an image: \(url.absoluteString)") }
        task.didReceive(URLResponse(url: url, mimeType: sniffed.mime, expectedContentLength: data.count, textEncodingName: nil))
        task.didReceive(data)
        task.didFinish()
    }

    private func fail(_ task: any WKURLSchemeTask, _ reason: String) {
        NSLog("Preview image: %@", reason)
        guard !stopped.contains(ObjectIdentifier(task)) else { return }
        task.didFailWithError(URLError(.resourceUnavailable))
    }
}

// MARK: Clipboard

@MainActor
enum ImageClipboard {
    /// Writes one clipboard item with the image bytes in their own type, plus TIFF when that type isn't
    /// PNG or TIFF. No text type, so apps paste the picture rather than a name. False if `data` isn't an image.
    @discardableResult
    static func writeImage(_ data: Data, to pb: NSPasteboard = .general) -> Bool {
        guard let sniffed = ImageIngest.sniff(data), let type = UTType(mimeType: sniffed.mime) else { return false }
        let item = NSPasteboardItem()
        item.setData(data, forType: NSPasteboard.PasteboardType(type.identifier))
        if type != .png && type != .tiff {
            guard let tiff = NSImage(data: data)?.tiffRepresentation else { return false }
            item.setData(tiff, forType: .tiff)
        }
        pb.clearContents()
        return pb.writeObjects([item])
    }

    /// Copies the image behind a preview Copy image link. Shows "Image copied." or an error.
    static func copy(link url: URL, notesFolder: URL?, status: EditorStatus?) {
        if let file = PreviewImageSchemeHandler.file(for: url, notesFolder: notesFolder),
           let data = try? Data(contentsOf: file, options: .mappedIfSafe), writeImage(data) {
            status?.show("Image copied.")
        } else {
            NSLog("Copy image failed: %@", url.absoluteString)
            status?.show("This image couldn't be copied.")
        }
    }

    /// Rendered HTML with local images inlined as data URLs, for the clipboard or a standalone file.
    /// Images that can't be read are dropped; remote images keep their original URL.
    static func inlineImages(_ html: String, notesFolder: URL?) -> String {
        guard let rx = try? NSRegularExpression(pattern: "src=\"((?:\(PreviewImageSchemeHandler.asset)|\(PreviewImageSchemeHandler.remote))://[^\"]+)\"") else { return html }
        let ns = html as NSString
        var out = html
        for m in rx.matches(in: html, range: NSRange(location: 0, length: ns.length)).reversed() {
            let raw = ns.substring(with: m.range(at: 1)).replacingOccurrences(of: "&amp;", with: "&")
            guard let url = URL(string: raw) else { continue }
            var replacement = ""
            if url.scheme == PreviewImageSchemeHandler.remote {
                replacement = String(url.path(percentEncoded: true).drop { $0 == "/" }).removingPercentEncoding ?? ""
            } else if let file = PreviewImageSchemeHandler.file(for: url, notesFolder: notesFolder),
                      let data = try? Data(contentsOf: file), let sniffed = ImageIngest.sniff(data) {
                replacement = "data:\(sniffed.mime);base64,\(data.base64EncodedString())"
            }
            out = (out as NSString).replacingCharacters(in: m.range(at: 1), with: escapeAttribute(replacement))
        }
        return out
    }

    static func escapeAttribute(_ s: String) -> String {
        s.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "\"", with: "&quot;").replacingOccurrences(of: "<", with: "&lt;")
    }

    /// One clipboard item: HTML (images inlined), RTFD (with the images), RTF, and the Markdown source as plain text.
    static func writeRichText(html body: String, markdown: String, notesFolder: URL?, to pb: NSPasteboard = .general) -> Bool {
        let html = "<!doctype html><html><head><meta charset=\"utf-8\"></head><body>\(inlineImages(body, notesFolder: notesFolder))</body></html>"
        let item = NSPasteboardItem()
        item.setString(html, forType: .html)
        if let attributed = try? NSAttributedString(data: Data(html.utf8), options: [.documentType: NSAttributedString.DocumentType.html,
                                                                                     .characterEncoding: String.Encoding.utf8.rawValue],
                                                    documentAttributes: nil) {
            let range = NSRange(location: 0, length: attributed.length)
            if let rtfd = attributed.rtfd(from: range, documentAttributes: [:]) { item.setData(rtfd, forType: .rtfd) }
            if let rtf = attributed.rtf(from: range, documentAttributes: [:]) { item.setData(rtf, forType: .rtf) }
        }
        item.setString(markdown, forType: .string)
        pb.clearContents()
        return pb.writeObjects([item])
    }
}
