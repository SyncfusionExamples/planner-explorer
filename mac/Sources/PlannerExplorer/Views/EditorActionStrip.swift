// SPDX-License-Identifier: Apache-2.0
import SwiftUI
import AppKit
import UniformTypeIdentifiers

/// What an attach button in the editor's action strip offers (FEAT-fair-clover-UR5X). The extensions follow the
/// core's `attachments::kind_for`.
enum AttachKind: String, CaseIterable, Identifiable {
    case image, zip, office, pdf, markdown, log

    var id: String { rawValue }

    var title: String {
        switch self {
        case .image: return "Attach Image"
        case .zip: return "Attach Zip"
        case .office: return "Attach Office"
        case .pdf: return "Attach PDF"
        case .markdown: return "Attach Markdown"
        case .log: return "Attach Log"
        }
    }

    var symbol: String {
        switch self {
        case .image: return "photo"
        case .zip: return "doc.zipper"
        case .office: return "doc.richtext"
        case .pdf: return "doc.text.image"
        case .markdown: return "doc.text"
        case .log: return "doc.plaintext"
        }
    }

    var accessibilityID: String {
        switch self {
        case .image: return "attachImage"
        case .zip: return "attachZip"
        case .office: return "attachOffice"
        case .pdf: return "attachPDF"
        case .markdown: return "attachMarkdown"
        case .log: return "attachLog"
        }
    }

    var extensions: [String] {
        switch self {
        case .image: return ["png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "svg", "bmp", "tif", "tiff", "ico"]
        case .zip: return ["zip", "gz", "tgz", "tar", "7z", "rar", "bz2", "xz", "zst"]
        case .office: return ["doc", "docx", "dot", "dotx", "rtf", "odt", "pages", "xls", "xlsx", "xlsm", "xlt", "xltx", "csv", "tsv", "ods", "numbers", "ppt", "pptx", "pps", "ppsx", "pot", "potx", "odp", "key"]
        case .pdf: return ["pdf"]
        case .markdown: return ["md", "markdown", "mdown", "html", "htm", "txt", "text"]
        case .log: return ["log", "out", "err", "trace", "crash", "ips", "dmp", "stacktrace", "jsonl", "har", "txt", "text", "json", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf"]
        }
    }

    var typesLabel: String {
        switch self {
        case .image: return "images (PNG, JPEG, GIF, WebP, HEIC, SVG, …)"
        case .zip: return "archives (zip, tar.gz, 7z, rar, …)"
        case .office: return "Word, Excel, PowerPoint, OpenDocument, Pages, Numbers, Keynote and CSV files"
        case .pdf: return "PDF files"
        case .markdown: return "Markdown (.md, .markdown, .mdown), HTML (.html, .htm) and plain text (.txt, .text)"
        case .log: return "logs, crash reports, JSON, YAML, XML and other text files"
        }
    }

    /// The button's tooltip: the accepted types, then where the files go (`target`, for example
    /// "attachments/ in FEAT-0001" or "spec-assets/attachments/").
    func help(target: String) -> String {
        "\(title): \(typesLabel). Copied to \(target) so the assistant and coding agents can read them."
    }

    /// The folder (relative to the item folder, or under spec-assets/ for a spec) the files go to.
    var folder: String { self == .image ? "images" : "attachments" }

    var contentTypes: [UTType] {
        var types = extensions.compactMap { UTType(filenameExtension: $0) }
        if self == .zip { types.append(.archive) }
        if self == .log { types.append(.plainText) }
        if self == .markdown { types.append(contentsOf: [.plainText, .html]) }
        return types
    }
}

/// The strip above the status bar: six attach buttons, a separator and Expand Spec. Shown while an item or a spec
/// is open, hidden for a pending new file and during a review.
struct EditorActionStrip: View {
    @ObservedObject var workspace: Workspace
    @ObservedObject var document: Document
    @ObservedObject var model: AssistantModel

    var body: some View {
        if !document.isPendingNewFile && !document.inReview {
            VStack(spacing: 0) {
                Divider()
                HStack(spacing: 8) {
                    ViewThatFits(in: .horizontal) {
                        buttons(labels: true)
                        buttons(labels: false)
                    }
                    Spacer(minLength: 4)
                    Divider().frame(height: 16)
                    Button { workspace.runQuickAction(.expand) } label: {
                        Label("Expand Spec", systemImage: QuickAction.expand.symbol).lineLimit(1).fixedSize()
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                    .disabled(model.isRunning || !QuickAction.expand.isAvailable(workspace))
                    .help(model.hasKey ? QuickAction.expand.help : "Add an OpenRouter key in Settings › AI")
                    .accessibilityIdentifier("expandSpec")
                }
                .padding(.horizontal, 10)
                .frame(height: 30)
            }
        }
    }

    private func buttons(labels: Bool) -> some View {
        HStack(spacing: labels ? 10 : 12) {
            ForEach(AttachKind.allCases) { k in
                Button { workspace.attachFromStrip(k, to: document) } label: {
                    if labels {
                        Label(k.title, systemImage: k.symbol).lineLimit(1).fixedSize()
                    } else {
                        Image(systemName: k.symbol)
                    }
                }
                .buttonStyle(.borderless)
                .controlSize(.small)
                .font(.system(size: 11))
                .help(k.help(target: target(k)))
                .accessibilityLabel(k.title)
                .accessibilityIdentifier(k.accessibilityID)
            }
        }
    }

    private func target(_ k: AttachKind) -> String {
        workspace.isSpec(document.path) ? "spec-assets/\(k.folder)/" : "\(k.folder)/ in \(document.info.id ?? document.displayName)"
    }
}

extension Workspace {
    static let maxAttachmentBytes = 50 * 1024 * 1024

    /// An attach button in the editor strip: pick files of that kind, copy them into the item's (or spec's)
    /// folder, list them in the front matter and link them from the text.
    func attachFromStrip(_ kind: AttachKind, to doc: Document) {
        guard !doc.isPendingNewFile, !doc.inReview else { return }
        let caret = mode.showsEditor && doc.editor.textView.window?.firstResponder === doc.editor.textView
        if let path = ProcessInfo.processInfo.environment["PLANNER_EXPLORER_UITEST_PICK"], !path.isEmpty {
            attachPicked(path.split(separator: "\n").map { URL(fileURLWithPath: String($0)) }, kind: kind, to: doc, atCaret: caret)
            return
        }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.allowedContentTypes = kind.contentTypes
        let where_ = isSpec(doc.path) ? "spec-assets/\(kind.folder)/" : "\(kind.folder)/ in \(doc.info.id ?? doc.displayName)"
        panel.message = "Copied to \(where_) so the assistant and coding agents can read them."
        panel.prompt = "Attach"
        guard let window = windowController?.window else { return }
        panel.beginSheetModal(for: window) { [weak self] resp in
            guard resp == .OK else { return }
            MainActor.assumeIsolated { self?.attachPicked(panel.urls, kind: kind, to: doc, atCaret: caret) }
        }
    }

    func attachPicked(_ urls: [URL], kind: AttachKind, to doc: Document, atCaret: Bool) {
        var accepted: [URL] = []
        var refused: [String] = []
        for u in urls {
            let v = try? u.resourceValues(forKeys: [.isDirectoryKey, .fileSizeKey])
            if v?.isDirectory == true {
                refused.append("“\(u.lastPathComponent)” is a folder. Zip it first, then use Attach Zip.")
            } else if let size = v?.fileSize, size > Self.maxAttachmentBytes {
                refused.append("\(u.lastPathComponent) is \(size / (1024 * 1024)) MB; files over 50 MB aren't attached. Keep large files outside the repo and link to them.")
            } else {
                accepted.append(u)
            }
        }
        if !refused.isEmpty { report(PlannerError.Invalid(msg: refused.joined(separator: " "))) }
        guard !accepted.isEmpty else { return }
        let added = addAttachments(accepted, to: doc, insertLinks: false, flashResult: false)
        guard !added.isEmpty else { return }
        let target = documentFor(doc.path) ?? doc
        let links = added.map { a -> (image: Bool, md: String) in
            let name = (a.link as NSString).lastPathComponent
            let image = a.info.kind == .image
            return (image, image ? "![\(name)](\(a.link))" : "[\(name)](\(a.link))")
        }
        let caret = target.editor.textView.selectedRange()
        let text = target.text as NSString
        if atCaret && mode.showsEditor && caret.location >= Self.frontMatterEnd(target.text) && caret.location <= text.length {
            // On a line of its own when the caret is mid-line, so an image is its own block.
            let atLineStart = caret.location == 0 || text.character(at: caret.location - 1) == 10
            target.editor.insertAtCaret((atLineStart ? "" : "\n") + links.map(\.md).joined(separator: "\n") + "\n")
        } else {
            target.editor.replaceText(with: Self.appendLinks(links, to: target.text), actionName: "Insert Links")
        }
        target.save()
        let n = added.count
        if kind == .image {
            windowController?.flash("Attached \(n) image\(n == 1 ? "" : "s") to images/.")
        } else {
            windowController?.flash("Attached \(n) file\(n == 1 ? "" : "s") to attachments/.")
        }
    }

    /// The UTF-16 offset just past the front matter (0 when there is none). A link is never inserted inside it.
    static func frontMatterEnd(_ text: String) -> Int {
        let ns = text as NSString
        guard ns.hasPrefix("---\n") || ns.hasPrefix("---\r\n") else { return 0 }
        var search = NSRange(location: 3, length: ns.length - 3)
        while true {
            let r = ns.range(of: "\n---", options: [], range: search)
            if r.location == NSNotFound { return 0 }
            let after = r.location + r.length
            if after == ns.length { return after }
            let c = ns.character(at: after)
            if c == 10 { return after + 1 }
            if c == 13 { return min(after + 2, ns.length) }
            search = NSRange(location: after, length: ns.length - after)
        }
    }

    /// Appends links at the end of a document: images as their own paragraphs, other files as a list under
    /// `## Attachments` (created when missing).
    static func appendLinks(_ links: [(image: Bool, md: String)], to text: String) -> String {
        var out = text
        func trimEnd(_ s: String) -> String {
            var s = s
            while s.hasSuffix("\n") || s.hasSuffix(" ") { s.removeLast() }
            return s
        }
        let images = links.filter(\.image).map(\.md)
        let files = links.filter { !$0.image }.map { "- " + $0.md }
        if !images.isEmpty {
            out = trimEnd(out) + "\n\n" + images.joined(separator: "\n\n") + "\n"
        }
        guard !files.isEmpty else { return out }
        var lines = out.components(separatedBy: "\n")
        if let h = lines.firstIndex(where: { $0.trimmingCharacters(in: .whitespaces).lowercased() == "## attachments" }) {
            // The end of the section: the next heading of level 1 or 2, else the end of the document.
            var end = lines.count
            for i in (h + 1)..<lines.count {
                let t = lines[i]
                if t.hasPrefix("# ") || t.hasPrefix("## ") { end = i; break }
            }
            var insertAt = end
            while insertAt > h + 1 && lines[insertAt - 1].trimmingCharacters(in: .whitespaces).isEmpty { insertAt -= 1 }
            var block = files
            if insertAt == h + 1 { block.insert("", at: 0) }
            if end < lines.count { block.append("") }
            lines.insert(contentsOf: block, at: insertAt)
            out = lines.joined(separator: "\n")
            if !out.hasSuffix("\n") { out += "\n" }
            return out
        }
        return trimEnd(out) + "\n\n## Attachments\n\n" + files.joined(separator: "\n") + "\n"
    }
}
