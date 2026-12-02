import AppKit
import ImageIO
import UniformTypeIdentifiers
import MarkdownCore

/// Overrides used by the in-app self test.
@MainActor
enum TestHooks {
    static var autoConvertPaste: Bool?
    /// Called with each image the paste/drop reader hands to the pipeline, before it is processed.
    static var onImageInput: (([ImageInput]) -> Void)?
    /// Launched with `--ui-test`: no confirmations that UI tests can't answer.
    static var isUITest: Bool { LaunchFlags.uiTest }
}

/// An image arriving from a paste, a drop or the file picker.
enum ImageInput: Sendable, Equatable {
    case file(URL)
    case data(Data, name: String)

    var label: String {
        switch self {
        case .file(let url): return url.lastPathComponent
        case .data(_, let name): return name
        }
    }

    /// The bytes and source name. Files are size-checked before they are read.
    func load(maxBytes: Int) throws -> (Data, String) {
        switch self {
        case .data(let data, let name):
            guard data.count <= maxBytes else { throw ImageIngestError.tooLarge }
            return (data, name)
        case .file(let url):
            let v = try url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
            guard v.isRegularFile == true else { throw ImageIngestError.invalid }
            guard (v.fileSize ?? 0) <= maxBytes else { throw ImageIngestError.tooLarge }
            return (try Data(contentsOf: url, options: .mappedIfSafe), url.lastPathComponent)
        }
    }

    // MARK: Reading the clipboard or a drop

    /// Image types the pasteboard can hold, most specific first in the pasteboard's own order.
    static var readableImageTypes: Set<String> {
        Set(NSImage.imageTypes + [UTType.png.identifier, UTType.tiff.identifier])
    }

    /// Is this file an image the editor can embed?
    static func isImageFile(_ url: URL) -> Bool { ImageNaming.isImage(url) }

    /// The images on a pasteboard, or nil when it holds none and normal paste/drop applies:
    /// 1. image file URLs (Live Photo packages give their still, paired movies are skipped; other files and
    ///    folders are left to the normal handling), else 2. the first decodable image type, named
    ///    `pasted-image.<ext>`. Image data that comes with rich text (a copy from Word or Excel) is text.
    static func read(_ pb: NSPasteboard) -> [ImageInput]? {
        if let urls = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL], !urls.isEmpty {
            let files = ImageSources.files(from: urls).filter { url in
                ImageNaming.isImage(url) && (try? url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) != true
            }
            return files.isEmpty ? nil : files.map { .file($0) }
        }
        let types = pb.types ?? []
        guard !hasRichText(types) else { return nil }
        let readable = readableImageTypes
        for type in types where readable.contains(type.rawValue) {
            guard let data = pb.data(forType: type), ImageIngest.sniff(data) != nil else { continue }
            let ext = UTType(type.rawValue)?.preferredFilenameExtension ?? "png"
            return [.data(data, name: "pasted-image.\(ext)")]
        }
        return nil
    }

    private static func hasRichText(_ types: [NSPasteboard.PasteboardType]) -> Bool {
        types.contains(.string) && (types.contains(.rtf) || types.contains(.html) || types.contains(.rtfd))
    }

    /// A cheap check from the types alone (no data read), for Paste validation and drag feedback.
    static func canRead(_ pb: NSPasteboard) -> Bool {
        if pb.canReadObject(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) { return true }
        let types = pb.types ?? []
        let readable = readableImageTypes
        return !hasRichText(types) && types.contains { readable.contains($0.rawValue) }
    }
}

/// Where pasted and dropped images go: the item's own `images/` folder, or `spec-assets/images/` for a spec.md
/// (via the Rust core), linked relative to the Markdown file.
struct ImageDestination: Sendable {
    let repo: PlannerRepo
    let mdPath: String
    let isSpec: Bool

    /// Writes a prepared image and returns its Markdown link. Pasted image data is named
    /// `pasted-<yyyyMMdd-HHmmss>.png` (spec 7.1).
    func store(_ image: PreparedImage) throws -> String {
        var name = image.filename
        if name.lowercased().hasPrefix("pasted-image") || name.lowercased().hasPrefix("downloaded-image") {
            let f = DateFormatter()
            f.dateFormat = "yyyyMMdd-HHmmss"
            let prefix = name.lowercased().hasPrefix("pasted-image") ? "pasted" : "image"
            name = "\(prefix)-\(f.string(from: Date())).\(image.ext)"
        }
        if isSpec {
            // A spec has no front matter: the core stores it in spec-assets/images/ and lists it in attachments.yaml.
            let added = try repo.addAttachmentBytes(mdPath: mdPath, name: name, bytes: image.data)
            return "![](\(ImageNaming.markdownPath(added.link, style: .angleBrackets)))"
        }
        let target = try repo.imageTarget(mdPath: mdPath, fileName: name)
        try image.data.write(to: URL(fileURLWithPath: target.absolutePath), options: .atomic)
        let alt = (name as NSString).deletingPathExtension.replacingOccurrences(of: "[", with: "").replacingOccurrences(of: "]", with: "")
        return "![\(alt)](\(ImageNaming.markdownPath(target.linkPath, style: .angleBrackets)))"
    }
}

/// Paste handling, image ingest into the item's images folder, and link/image helpers.
extension EditorController {
    struct ImageRef {
        var range: NSRange
        var pathRange: NSRange
        var raw: String
        var alt: String
        var isTag: Bool
        var url: URL?
        var isRemote: Bool
    }

    // MARK: Paste

    func handlePaste(_ pb: NSPasteboard) -> Bool {
        // 0. Files copied in Finder that aren't images: attachments, with a link at the caret (spec 7.2).
        if let urls = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL],
           !urls.isEmpty, !urls.allSatisfy({ ImageInput.isImageFile($0) }) {
            let images = urls.filter { ImageInput.isImageFile($0) }
            attachFiles(urls.filter { !ImageInput.isImageFile($0) })
            if !images.isEmpty { insertImageFiles(images) }
            return true
        }
        // 1–2. Image files or image data.
        if let images = ImageInput.read(pb) {
            ingestImages(images)
            return true
        }
        // 3. HTML with images or lists (Teams, Outlook, Loop, browsers): plain text would lose the images and the
        //    list markers and nesting, so convert the HTML to Markdown and store each embedded image in images/.
        if let html = pb.string(forType: .html), HTMLMarkdown.hasImages(html) || HTMLMarkdown.hasLists(html),
           !isInCodeBlock(textView.selectedRange().location) {
            pasteHTMLWithImages(html)
            return true
        }
        guard let string = pb.string(forType: .string), !string.isEmpty else { return false }
        let sel = textView.selectedRange()
        let trimmed = string.trimmingCharacters(in: .whitespacesAndNewlines)
        // 4. URL over a selection → link.
        if sel.length > 0, trimmed.range(of: "^(https?|mailto|ftp)://?\\S+$", options: .regularExpression) != nil || trimmed.hasPrefix("mailto:") {
            let label = nsText.substring(with: sel)
            if !label.contains("\n") {
                let rep = "[\(label)](\(trimmed))"
                apply(TextEdit(range: sel, replacement: rep, selection: NSRange(location: sel.location + (rep as NSString).length, length: 0)), actionName: "Paste Link")
                return true
            }
        }
        guard !isInCodeBlock(sel.location) else { return false }
        // 5. Tabular data → offer a Markdown table.
        if let sep = MarkdownTable.detectDelimiter(trimmed), sep == "\t" || trimmed.components(separatedBy: "\n").count >= 2,
           let table = MarkdownTable.fromDelimited(trimmed, separator: sep), table.columnCount >= 2 {
            if askConvert(kind: sep == "\t" ? "tab-separated data" : "CSV data") {
                apply(MarkdownEditing.insertBlock(nsText, selection: sel, block: table.formatted()), actionName: "Paste Table")
                return true
            }
            return false
        }
        if let html = pb.string(forType: .html), let rows = HTMLTableParser.rows(from: html), rows.count >= 1, let header = rows.first {
            if askConvert(kind: "an HTML table") {
                var t = MarkdownTable(header: header, rows: Array(rows.dropFirst()))
                t.layoutWidth = tableLayoutWidth
                apply(MarkdownEditing.insertBlock(nsText, selection: sel, block: t.formatted()), actionName: "Paste Table")
                return true
            }
        }
        return false
    }

    private func askConvert(kind: String) -> Bool {
        if let auto = TestHooks.autoConvertPaste { return auto }
        let alert = NSAlert()
        alert.messageText = "Convert to a Markdown table?"
        alert.informativeText = "The clipboard holds \(kind)."
        alert.addButton(withTitle: "Convert to Table")
        alert.addButton(withTitle: "Paste as Text")
        return alert.runModal() == .alertFirstButtonReturn
    }

    // MARK: Inserting images

    /// The item's images folder, or nil (with a message) when the document can't hold images yet.
    func imageDestination() -> ImageDestination? {
        do { return try document.imageDestination() } catch {
            status.show(errorMessage(error), seconds: 8)
            return nil
        }
    }

    /// Copies dropped non-image files into the item's attachments folder and lists them in the front matter.
    func attachFiles(_ urls: [URL]) {
        document.workspace?.addAttachments(urls, to: document, insertLinks: true)
    }

    /// Inserts Markdown at the caret as one undo step (a link from the Attachments tab or a pasted file).
    func insertAtCaret(_ markdown: String) {
        guard textView.isEditable else { NSSound.beep(); return }
        let sel = textView.selectedRange()
        apply(TextEdit(range: sel, replacement: markdown, selection: NSRange(location: sel.location + (markdown as NSString).length, length: 0)), actionName: "Insert Link")
        invalidateImageCache()
    }

    func insertImageFiles(_ urls: [URL]) {
        ingestImages(urls.map { .file($0) })
    }

    /// Validates, converts and stores images off the main thread, then inserts one `![name](images/<name>)`
    /// block per image at the caret as one undo step. The result always goes to this item. Each failure is reported.
    func ingestImages(_ inputs: [ImageInput]) {
        TestHooks.onImageInput?(inputs)
        guard !inputs.isEmpty, textView.isEditable, let dest = imageDestination() else { return }
        let convert = AppSettings.shared.convertImagesToPNG
        status.busyCount += 1
        Task.detached(priority: .userInitiated) { [weak self] in
            var blocks: [String] = []
            var errors: [String] = []
            for input in inputs {
                do {
                    let (data, name) = try input.load(maxBytes: ImageLimits.maxInput(converting: convert))
                    let image = try ImageIngest.prepare(data, sourceName: name, convertToPNG: convert)
                    blocks.append(try dest.store(image) + "\n")
                } catch let e as ImageIngestError {
                    errors.append(inputs.count > 1 ? "\(input.label): \(e.message)" : e.message)
                } catch {
                    errors.append("\(input.label): \(error.localizedDescription)")
                }
            }
            await MainActor.run { [blocks, errors] in self?.finishIngest(blocks: blocks, errors: errors) }
        }
    }

    /// Rich paste of HTML that holds images: the Markdown goes in at the caret as one undo step once every image
    /// is stored. `data:` and `file:` images are stored in images/; web images stay links; others (`blob:`, `cid:`)
    /// can't be read from the clipboard and are reported.
    func pasteHTMLWithImages(_ html: String) {
        guard textView.isEditable else { NSSound.beep(); return }
        let result = HTMLMarkdown.convert(html, tableWidth: tableLayoutWidth)
        let convert = AppSettings.shared.convertImagesToPNG
        let dest = result.images.isEmpty ? nil : imageDestination()
        if !result.images.isEmpty && dest == nil { return }
        status.busyCount += 1
        Task.detached(priority: .userInitiated) { [weak self] in
            var links: [String] = []
            var errors: [String] = []
            for img in result.images {
                let input: ImageInput
                if let (data, ext) = HTMLMarkdown.decodeDataURL(img.src) {
                    input = .data(data, name: "pasted-image.\(ext)")
                } else if let url = URL(string: img.src), url.isFileURL {
                    input = .file(url)
                } else if let url = URL(string: img.src), ["http", "https"].contains(url.scheme?.lowercased() ?? "") {
                    let alt = img.alt.replacingOccurrences(of: "[\\[\\]\n]", with: "", options: .regularExpression)
                    links.append("![\(alt)](\(img.src.contains(" ") ? "<\(img.src)>" : img.src))")
                    continue
                } else {
                    links.append("")
                    errors.append("An image couldn't be pasted: the app it came from didn't include its data.")
                    continue
                }
                do {
                    let (data, name) = try input.load(maxBytes: ImageLimits.maxInput(converting: convert))
                    let image = try ImageIngest.prepare(data, sourceName: name, convertToPNG: convert)
                    links.append(try dest!.store(image))
                } catch let e as ImageIngestError {
                    links.append("")
                    errors.append("\(input.label): \(e.message)")
                } catch {
                    links.append("")
                    errors.append("\(input.label): \(error.localizedDescription)")
                }
            }
            let markdown = HTMLMarkdown.fill(result.markdown, with: links)
            await MainActor.run { [errors] in self?.finishHTMLPaste(markdown, errors: errors) }
        }
    }

    private func finishHTMLPaste(_ markdown: String, errors: [String]) {
        status.busyCount -= 1
        if !errors.isEmpty { status.show(Array(Set(errors)).sorted().joined(separator: "  "), seconds: 8) }
        let md = markdown.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !md.isEmpty, textView.isEditable else { return }
        let sel = textView.selectedRange()
        if md.contains("\n") {
            apply(MarkdownEditing.insertBlock(nsText, selection: sel, block: md), actionName: "Paste")
        } else {
            apply(TextEdit(range: sel, replacement: md, selection: NSRange(location: sel.location + (md as NSString).length, length: 0)), actionName: "Paste")
        }
        invalidateImageCache()
        document.imagesChanged()
    }

    private func finishIngest(blocks: [String], errors: [String]) {
        status.busyCount -= 1
        if !errors.isEmpty { status.show(errors.joined(separator: "  "), seconds: 8) }
        guard !blocks.isEmpty else { return }
        let sel = textView.selectedRange()
        // Each image is its own block: start on a fresh line.
        let ns = nsText
        let atLineStart = sel.location == 0 || ns.character(at: sel.location - 1) == 10
        let rep = (atLineStart ? "" : "\n") + blocks.joined()
        apply(TextEdit(range: sel, replacement: rep, selection: NSRange(location: sel.location + (rep as NSString).length, length: 0)),
              actionName: blocks.count > 1 ? "Insert Images" : "Insert Image")
        invalidateImageCache()
        document.imagesChanged()
    }

    /// `![](https://)` with the caret in the brackets, or the selection as alt text with `https://` selected.
    func insertImageLink() {
        let sel = textView.selectedRange()
        let t = ImageReference.linkTemplate(selection: nsText.substring(with: sel))
        apply(TextEdit(range: sel, replacement: t.text, selection: NSRange(location: sel.location + t.selection.location, length: t.selection.length)),
              actionName: "Image Link")
    }

    /// Replaces the whole text with `new` as one undo step, touching only the part that changed.
    func replaceText(with new: String, actionName: String) {
        let old = nsText, n = new as NSString
        guard old as String != new else { return }
        var start = 0
        while start < old.length, start < n.length, old.character(at: start) == n.character(at: start) { start += 1 }
        var oldEnd = old.length, newEnd = n.length
        while oldEnd > start, newEnd > start, old.character(at: oldEnd - 1) == n.character(at: newEnd - 1) { oldEnd -= 1; newEnd -= 1 }
        let sel = textView.selectedRange()
        let delta = newEnd - oldEnd
        let caret = sel.location >= oldEnd ? sel.location + delta : min(sel.location, start)
        apply(TextEdit(range: NSRange(location: start, length: oldEnd - start), replacement: n.substring(with: NSRange(location: start, length: newEnd - start)),
                       selection: NSRange(location: max(0, caret), length: 0)), actionName: actionName)
    }

    // MARK: Remove image, content-hash names

    /// Removes every reference to the image at `idx` (outside code), leaving the file in place.
    func removeImage(at idx: Int) {
        guard let ref = imageReference(at: idx) else { return }
        let path = ImageNaming.decodeMarkdownPath(ref.raw)
        replaceText(with: ImageReferenceScanner.removingReferences(to: path, in: text), actionName: "Remove Image")
    }

    /// A file URL with symbolic links resolved, also for a file that no longer exists.
    nonisolated static func canonical(_ url: URL) -> URL { URL(fileURLWithPath: FileIndex.canonicalPath(url)) }

    // MARK: Image references in source

    private static let mdImageRx = try! NSRegularExpression(pattern: "!\\[([^\\]\\n]*)\\]\\(([^)\\n]*)\\)")
    private static let tagImageRx = try! NSRegularExpression(pattern: "<img\\s[^>]*?src=\"([^\"]+)\"[^>]*>", options: .caseInsensitive)

    func imageReference(at idx: Int) -> ImageRef? {
        guard idx >= 0, idx <= nsText.length else { return nil }
        let lr = nsText.lineRange(for: NSRange(location: min(idx, max(nsText.length - 1, 0)), length: 0))
        for m in Self.mdImageRx.matches(in: text, range: lr) where NSLocationInRange(idx, m.range) {
            return makeRef(range: m.range, pathRange: m.range(at: 2), alt: nsText.substring(with: m.range(at: 1)), isTag: false)
        }
        for m in Self.tagImageRx.matches(in: text, range: lr) where NSLocationInRange(idx, m.range) {
            let tag = nsText.substring(with: m.range)
            let alt = tag.range(of: "alt=\"([^\"]*)\"", options: .regularExpression).map { String(tag[$0].dropFirst(5).dropLast()) } ?? ""
            return makeRef(range: m.range, pathRange: m.range(at: 1), alt: alt, isTag: true)
        }
        return nil
    }

    private func makeRef(range: NSRange, pathRange: NSRange, alt: String, isTag: Bool) -> ImageRef {
        let raw = nsText.substring(with: pathRange)
        let path = ImageNaming.decodeMarkdownPath(raw)
        let remote = path.hasPrefix("http://") || path.hasPrefix("https://")
        var url: URL?
        if remote { url = nil }
        else if path.hasPrefix("/") { url = URL(fileURLWithPath: path) }
        else if path.hasPrefix("file://") { url = URL(string: path) }
        else { url = document.resolve(path) }
        return ImageRef(range: range, pathRange: pathRange, raw: raw, alt: alt, isTag: isTag, url: url, isRemote: remote)
    }

    func setImageWidth(at idx: Int) {
        guard let ref = imageReference(at: idx) else { return }
        var current = ""
        if ref.isTag {
            let tag = nsText.substring(with: ref.range)
            if let r = tag.range(of: "width=\"(\\d+)\"", options: .regularExpression) { current = String(tag[r].filter(\.isNumber)) }
        }
        guard let w = Prompt.text(title: "Set Image Width", message: "Width in pixels (leave empty to remove):", initial: current.isEmpty ? "300" : current) else { return }
        let width = w.filter(\.isNumber)
        let path = ImageNaming.decodeMarkdownPath(ref.raw)
        let altAttr = ref.alt.isEmpty ? "" : " alt=\"\(ref.alt.replacingOccurrences(of: "\"", with: "&quot;"))\""
        let rep = width.isEmpty ? "![\(ref.alt)](\(ImageNaming.markdownPath(path, style: .angleBrackets)))"
                                : "<img src=\"\(path)\"\(altAttr) width=\"\(width)\">"
        apply(TextEdit(range: ref.range, replacement: rep, selection: NSRange(location: ref.range.location + (rep as NSString).length, length: 0)), actionName: "Set Image Width")
    }

    /// Downloads a remote image into the item's images folder (validated and converted like a pasted one) and relinks it.
    func downloadImage(at idx: Int) {
        guard let ref = imageReference(at: idx), ref.isRemote, let remote = URL(string: ImageNaming.decodeMarkdownPath(ref.raw)),
              let dest = imageDestination() else { return }
        let convert = AppSettings.shared.convertImagesToPNG
        status.busyCount += 1
        URLSession.shared.dataTask(with: remote) { [weak self] data, response, error in
            var result: Result<String, Error>
            if let data, error == nil {
                var name = remote.lastPathComponent
                if name.isEmpty || !ImageNaming.isImage(URL(fileURLWithPath: name)) { name = "downloaded-image" }
                result = Result { try dest.store(ImageIngest.prepare(data, sourceName: name, convertToPNG: convert)) }
            } else {
                result = .failure(error ?? URLError(.unknown))
            }
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.status.busyCount -= 1
                switch result {
                case .failure(let e as ImageIngestError):
                    self.status.show(e.message, seconds: 8)
                case .failure(let e):
                    self.status.show("Couldn't download the image: \(e.localizedDescription)", seconds: 8)
                case .success(let file):
                    guard let fresh = self.imageReference(at: ref.pathRange.location) else { return }
                    // `file` is a whole `![alt](images/x)` link; keep only its path.
                    let newPath = file.range(of: "](").map { String(file[$0.upperBound...].dropLast()) } ?? file
                    self.apply(TextEdit(range: fresh.pathRange, replacement: newPath, selection: NSRange(location: fresh.pathRange.location, length: (newPath as NSString).length)), actionName: "Download Image")
                    self.invalidateImageCache()
                    self.document.imagesChanged()
                }
            }
        }.resume()
    }

    // MARK: Links (Cmd-click)


    /// Opens a Markdown link at a location. Returns true if handled.
    /// The link under a character index (or just before it, for a click on a link's last character).
    func link(at idx: Int) -> LinkFinder.Link? {
        guard nsText.length > 0 else { return nil }
        let lr = nsText.lineRange(for: NSRange(location: min(idx, nsText.length - 1), length: 0))
        let line = nsText.substring(with: lr)
        for i in [idx, idx - 1] where i >= lr.location && i < NSMaxRange(lr) {
            if var l = LinkFinder.link(in: line, at: i - lr.location) {
                l.range.location += lr.location
                return l
            }
        }
        return nil
    }

    /// ⌘-click: web and mail links open in the default app, images open in their viewer, other targets
    /// (headings, relative paths) are handled by the window.
    func openLink(at idx: Int) -> Bool {
        guard let ws = document.workspace, let link = link(at: idx) else { return false }
        if let url = LinkFinder.externalURL(link.target) {
            NSWorkspace.shared.open(url)
            return true
        }
        if link.isImage, let ref = imageReference(at: link.range.location), let url = ref.url, FileManager.default.fileExists(atPath: url.path) {
            NSWorkspace.shared.open(url)
            return true
        }
        ws.windowController?.openRelativeLink(link.target, from: document)
        return true
    }

}
