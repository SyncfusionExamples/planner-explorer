// SPDX-License-Identifier: Apache-2.0
import SwiftUI
import AppKit
import QuickLookUI
import UniformTypeIdentifiers

/// The Attachments tab of a spec or item (spec 7.2): list, Add…, drag and drop, paste of copied files, and Open,
/// Quick Look, Reveal in Finder, Insert Link, Edit Description, Rename and Remove. A spec's files live in
/// `spec-assets/` next to it; an item's in its own `images/` and `attachments/` folders.
struct AttachmentsTabView: View {
    @ObservedObject var workspace: Workspace
    @ObservedObject var document: Document
    @State private var list: [AttachmentInfo] = []
    @State private var selection: Set<String> = []
    @State private var dropTargeted = false

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Button { add() } label: { Label("Add…", systemImage: "plus") }
                    .accessibilityIdentifier("addAttachment")
                Spacer()
                Text(location).font(.caption).foregroundStyle(.secondary)
            }
            .padding(8)
            Divider()
            Table(list, selection: $selection) {
                TableColumn("Name") { (a: AttachmentInfo) in AttachmentNameCell(attachment: a) }
                TableColumn("Kind") { (a: AttachmentInfo) in Text(Self.kindName(a.kind)) }.width(min: 60, ideal: 80)
                TableColumn("Size") { (a: AttachmentInfo) in Text(Self.sizeText(a.size)) }.width(min: 50, ideal: 70)
                TableColumn("Added") { (a: AttachmentInfo) in Text(a.added) }.width(min: 70, ideal: 90)
                TableColumn("Description") { (a: AttachmentInfo) in Text(a.description).foregroundStyle(.secondary) }
            }
            .contextMenu(forSelectionType: String.self) { files in
                if let f = files.first, files.count == 1 { menu(for: f) }
            } primaryAction: { files in
                files.forEach(open)
            }
            .accessibilityIdentifier("attachmentsTable")
            .onPasteCommand(of: [.fileURL]) { providers in
                loadURLs(providers) { add($0) }
            }
            if list.isEmpty {
                Text("No attachments yet. Drop files here, paste files copied in Finder (⌘V), or click Add….")
                    .foregroundStyle(.secondary)
                    .padding()
            }
        }
        .overlay(dropTargeted ? RoundedRectangle(cornerRadius: 8).stroke(Color.accentColor, lineWidth: 3).padding(4) : nil)
        .onDrop(of: [.fileURL], isTargeted: $dropTargeted) { providers in
            loadURLs(providers) { add($0) }
            return true
        }
        .onAppear(perform: reload)
        .onChange(of: document.path) { _, _ in reload() }
        .onReceive(workspace.$attachmentsVersion) { _ in reload() }
    }

    private var isSpec: Bool { workspace.isSpec(document.path) }
    private var location: String {
        isSpec ? "Stored in spec-assets/ next to \(document.path)" : "Stored in the item's images/ and attachments/ folders"
    }

    private func reload() {
        list = (try? workspace.repo.reconcileAttachments(mdPath: document.path)) ?? []
    }

    @ViewBuilder private func menu(for file: String) -> some View {
        Button("Open") { open(file) }
        Button("Quick Look") { quickLook(file) }
        Button("Reveal in Finder") { reveal(file) }
        Divider()
        Button("Insert Link") { insertLink(file) }
        Button("Edit Description…") { describe(file) }
        Button("Rename…") { rename(file) }
        Divider()
        Button("Remove…", role: .destructive) { remove(file) }
    }

    private func url(_ file: String) -> URL? {
        (try? workspace.repo.attachmentPath(mdPath: document.path, file: file)).map { URL(fileURLWithPath: $0) }
    }

    private func add() {
        if let path = ProcessInfo.processInfo.environment["PLANNER_EXPLORER_UITEST_PICK"], !path.isEmpty {
            add([URL(fileURLWithPath: path)])
            return
        }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.prompt = "Add"
        panel.message = "Images go in images/, everything else in attachments/."
        if panel.runModal() == .OK { add(panel.urls) }
    }

    func add(_ urls: [URL]) {
        workspace.addAttachments(urls, to: document, insertLinks: false)
        reload()
    }

    private func open(_ file: String) { if let u = url(file) { NSWorkspace.shared.open(u) } }
    private func reveal(_ file: String) { if let u = url(file) { NSWorkspace.shared.activateFileViewerSelecting([u]) } }

    private func quickLook(_ file: String) {
        guard let u = url(file) else { return }
        QuickLookCoordinator.shared.show(u)
    }

    private func insertLink(_ file: String) {
        guard let link = try? workspace.repo.attachmentLink(mdPath: document.path, file: file) else { return }
        let name = (file as NSString).lastPathComponent
        let target = link.replacingOccurrences(of: " ", with: "%20")
        let md = Self.symbol(for: attachmentKind(fileName: file)) == "photo" ? "![](\(target))" : "[\(name)](\(target))"
        document.showAttachments = false
        document.editor.insertAtCaret(md)
    }

    private func describe(_ file: String) {
        let current = list.first { $0.file == file }?.description ?? ""
        guard let d = Prompt.text(title: "Describe “\((file as NSString).lastPathComponent)”", message: "The assistant and coding agents read this description to decide whether the file is relevant.", initial: current, allowEmpty: true) else { return }
        workspace.saveAll()
        do { try workspace.repo.setAttachmentDescription(mdPath: document.path, file: file, description: d) } catch { workspace.report(error) }
        workspace.reloadOpenDocument(document.path)
        reload()
    }

    private func rename(_ file: String) {
        let name = (file as NSString).lastPathComponent
        guard let new = Prompt.text(title: "Rename “\(name)”", message: "Links to it in \((document.path as NSString).lastPathComponent) are updated.", initial: name), new != name else { return }
        workspace.saveAll()
        do { _ = try workspace.repo.renameAttachment(mdPath: document.path, file: file, newName: new) } catch { workspace.report(error) }
        workspace.reloadOpenDocument(document.path)
        reload()
    }

    private func remove(_ file: String) {
        let name = (file as NSString).lastPathComponent
        let linked = (try? workspace.repo.attachmentIsLinked(mdPath: document.path, file: file)) ?? false
        let warning = linked ? " It is still linked from \((document.path as NSString).lastPathComponent); the link will show as missing." : ""
        guard Prompt.confirm("Remove “\(name)”?", message: "The file is deleted.\(warning) You can get it back from git if it was committed.", ok: "Remove", destructive: true) else { return }
        workspace.saveAll()
        do { _ = try workspace.repo.removeAttachment(mdPath: document.path, file: file) } catch { workspace.report(error) }
        workspace.reloadOpenDocument(document.path)
        reload()
    }

    static func sizeText(_ size: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(size), countStyle: .file)
    }

    static func symbol(for kind: AttachmentKind) -> String {
        switch kind {
        case .image: return "photo"
        case .word: return "doc.richtext"
        case .excel: return "tablecells"
        case .powerPoint: return "rectangle.on.rectangle"
        case .pdf: return "doc.text"
        case .markdown: return "doc.plaintext"
        case .archive: return "doc.zipper"
        case .text, .log: return "doc.text"
        case .other: return "doc"
        }
    }

    static func kindName(_ kind: AttachmentKind) -> String {
        switch kind {
        case .image: return "Image"
        case .word: return "Word"
        case .excel: return "Excel"
        case .powerPoint: return "PowerPoint"
        case .pdf: return "PDF"
        case .markdown: return "Markdown"
        case .archive: return "Archive"
        case .text: return "Text"
        case .log: return "Log"
        case .other: return "Other"
        }
    }
}

struct AttachmentNameCell: View {
    let attachment: AttachmentInfo
    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: AttachmentsTabView.symbol(for: attachment.kind))
                .foregroundStyle(attachment.exists ? Color.accentColor : Color.red)
            Text((attachment.file as NSString).lastPathComponent).strikethrough(!attachment.exists)
        }
        .help(attachment.file)
    }
}

/// Shows one file in the shared Quick Look panel.
@MainActor
final class QuickLookCoordinator: NSObject, QLPreviewPanelDataSource {
    static let shared = QuickLookCoordinator()
    private var url: URL?

    func show(_ url: URL) {
        self.url = url
        guard let panel = QLPreviewPanel.shared() else { return }
        panel.dataSource = self
        panel.reloadData()
        panel.makeKeyAndOrderFront(nil)
    }

    nonisolated func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int { 1 }
    nonisolated func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! {
        MainActor.assumeIsolated { url as NSURL? }
    }
}

extension AttachmentInfo: @retroactive Identifiable {
    public var id: String { file }
}
