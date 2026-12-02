// SPDX-License-Identifier: Apache-2.0
import AppKit
import Combine
import MarkdownCore

/// One open tab: a Markdown file in the repo (usually an item's README.md) and its editor.
@MainActor
final class Document: ObservableObject, Identifiable {
    /// The tab's id.
    let id = UUID()
    /// The file, relative to the repo root. Changes when the item is converted, renumbered or renamed.
    @Published private(set) var path: String
    @Published private(set) var title: String
    /// Front matter fields shown in the item header.
    @Published private(set) var info: FrontMatterInfo
    @Published private(set) var progress: (done: Int, total: Int) = (0, 0)
    @Published private(set) var isDirty = false {
        didSet { if oldValue != isDirty { workspace?.windowController?.updateTitle() } }
    }
    /// The file is in Claude review mode (read-only until resolved).
    @Published var inReview = false {
        // The content area observes the workspace, not each document, and shows the review view from this flag.
        didSet { if oldValue != inReview { workspace?.objectWillChange.send() } }
    }
    /// A file that isn't on disk yet.
    var isPendingNewFile = false
    /// The Attachments tab is showing instead of the editor (spec 7.2).
    @Published var showAttachments = false {
        // The content area observes the workspace, not each document, and shows the Attachments tab from this flag.
        didSet { if oldValue != showAttachments { workspace?.objectWillChange.send() } }
    }

    weak var workspace: Workspace?
    /// Text as last loaded from or saved to disk.
    private(set) var savedText: String
    /// The file's modification date when last loaded or saved, to notice outside changes.
    private(set) var diskDate: Date?
    private var autosaveWork: DispatchWorkItem?
    private var infoWork: DispatchWorkItem?
    private(set) lazy var editor: EditorController = EditorController(document: self, text: savedText)

    /// Restored selection and scroll position, applied when the editor is created.
    var pendingSelection: Int?
    var pendingScrollLine: Int?

    init(path: String, text: String, workspace: Workspace) {
        self.path = path
        self.workspace = workspace
        savedText = text
        info = parseFrontMatter(text: text)
        title = Self.title(for: text, path: path)
        diskDate = Self.modificationDate(workspace.url(for: path))
        updateProgress(text)
    }

    /// A tab for a file that only exists in a pending review.
    init(pendingNewFile path: String, workspace: Workspace) {
        self.path = path
        self.workspace = workspace
        savedText = ""
        info = parseFrontMatter(text: "")
        title = (path as NSString).lastPathComponent
        isPendingNewFile = true
    }

    var displayName: String {
        if let id = info.id { return "\(id) \(title)" }
        return title
    }
    var text: String { editor.text }
    var fileURL: URL { workspace?.url(for: path) ?? URL(fileURLWithPath: path) }
    var directoryURL: URL { fileURL.deletingLastPathComponent() }
    var relativePath: String { path }

    static func title(for text: String, path: String) -> String {
        let info = parseFrontMatter(text: text)
        if let t = info.title, !t.isEmpty { return t }
        let skip = min(Int(info.utf16Length), text.utf16.count)
        let start = String.Index(utf16Offset: skip, in: text)
        let body = text[start...]
        for line in body.split(separator: "\n", omittingEmptySubsequences: true) {
            if line.hasPrefix("# ") { return String(line.dropFirst(2)).trimmingCharacters(in: .whitespaces) }
        }
        let name = (path as NSString).lastPathComponent
        if name.lowercased() == "readme.md" { return ((path as NSString).deletingLastPathComponent as NSString).lastPathComponent }
        return (name as NSString).deletingPathExtension
    }

    static func modificationDate(_ url: URL) -> Date? {
        (try? url.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate
    }

    /// A path from an image or link in this file, resolved against the file's folder. Nil if it leaves the repo.
    func resolve(_ link: String) -> URL? {
        var p = link.trimmingCharacters(in: .whitespaces)
        if p.hasPrefix("<") && p.hasSuffix(">") { p = String(p.dropFirst().dropLast()) }
        p = p.removingPercentEncoding ?? p
        guard !p.isEmpty, !p.contains("://") else { return nil }
        let url = p.hasPrefix("/") ? URL(fileURLWithPath: p) : directoryURL.appendingPathComponent(p).standardizedFileURL
        guard let root = workspace?.rootURL, FileIndex.isInside(url, root: root) else { return nil }
        return url
    }

    // MARK: Editing callbacks

    private var dirtyCheckWork: DispatchWorkItem?

    func textDidChange() {
        if !isDirty { isDirty = true }
        dirtyCheckWork?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            let ns = self.editor.nsText
            if ns.length < 2_000_000 && ns.isEqual(to: self.savedText) { self.isDirty = false }
        }
        dirtyCheckWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4, execute: work)
        scheduleAutosave()
        scheduleInfoUpdate()
        workspace?.documentTextChanged(self)
    }

    private func scheduleInfoUpdate() {
        infoWork?.cancel()
        let work = DispatchWorkItem { [weak self] in self?.refreshInfo() }
        infoWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3, execute: work)
    }

    private func refreshInfo() {
        let text = editor.text
        let newInfo = parseFrontMatter(text: text)
        if newInfo != info { info = newInfo }
        let t = Self.title(for: text, path: path)
        if t != title {
            title = t
            workspace?.documentTitleChanged(self)
        }
        updateProgress(text)
    }

    private func updateProgress(_ text: String) {
        let p = checklistProgress(text: text)
        let new = (Int(p[0]), Int(p[1]))
        if new != progress { progress = new }
    }

    func scheduleAutosave() {
        autosaveWork?.cancel()
        guard isDirty else { return }
        let work = DispatchWorkItem { [weak self] in self?.save() }
        autosaveWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.0, execute: work)
    }

    // MARK: Saving

    /// Writes the text to disk (atomically). For planner items with an `updated:` field, sets it to today first.
    @discardableResult
    func save() -> Bool {
        autosaveWork?.cancel()
        guard !inReview, !isPendingNewFile else { return false }
        guard !editor.nsText.isEqual(to: savedText) else {
            if isDirty { isDirty = false }
            return true
        }
        if AppSettings.shared.autoUpdateDate, info.id != nil, let edit = updatedDateEdit(text: editor.text) {
            editor.replaceLine(NSRange(location: Int(edit.utf16Start), length: Int(edit.utf16Length)), with: edit.replacement, actionName: "Update Date")
        }
        let text = editor.text
        if let disk = Self.modificationDate(fileURL), let known = diskDate, disk > known.addingTimeInterval(0.5),
           let onDisk = try? String(contentsOf: fileURL, encoding: .utf8), onDisk != savedText {
            // Changed outside the app since it was loaded: don't overwrite silently.
            let alert = NSAlert()
            alert.messageText = "“\(path)” changed on disk"
            alert.informativeText = "Another app (or git) changed this file while it was open here. Keep your version, or load the version on disk?"
            alert.addButton(withTitle: "Keep Mine")
            alert.addButton(withTitle: "Load from Disk")
            if alert.runModal() == .alertSecondButtonReturn {
                reload(with: onDisk)
                return true
            }
        }
        do {
            try FileManager.default.createDirectory(at: directoryURL, withIntermediateDirectories: true)
            try text.write(to: fileURL, atomically: true, encoding: .utf8)
        } catch {
            NSAlert(error: error).runModal()
            return false
        }
        savedText = text
        diskDate = Self.modificationDate(fileURL)
        isDirty = false
        refreshInfo()
        workspace?.documentSaved(self)
        return true
    }

    /// Replaces the text with the version on disk (after a review decision or an outside change).
    func reload(with text: String) {
        savedText = text
        editor.replaceAllText(text, undoable: false)
        isDirty = false
        diskDate = Self.modificationDate(fileURL)
        refreshInfo()
        workspace?.documentTextChanged(self)
    }

    /// Reloads from disk if the file changed outside the app and there are no unsaved edits. Returns true if it did.
    @discardableResult
    func reloadIfChangedOnDisk() -> Bool {
        guard !inReview, !isPendingNewFile, let disk = Self.modificationDate(fileURL) else { return false }
        guard diskDate == nil || disk > diskDate!.addingTimeInterval(0.5) else { return false }
        guard let onDisk = try? String(contentsOf: fileURL, encoding: .utf8) else { return false }
        guard onDisk != savedText else { diskDate = disk; return false }
        // With unsaved edits, keep the old date so the next save still asks before overwriting the new text.
        if isDirty { return false }
        reload(with: onDisk)
        return true
    }

    /// The file was moved (by the app or outside it) without its text changing: point the tab at the new path,
    /// keeping unsaved edits.
    func relocate(to newPath: String) {
        path = newPath
        diskDate = Self.modificationDate(fileURL)
        workspace?.documentTitleChanged(self)
    }

    /// The item moved (converted to a folder, renumbered): keep the tab, point it at the new file.
    func moved(to newPath: String, text: String) {
        path = newPath
        reload(with: text)
    }

    /// Marks text written by another component (review resolution) as the saved state.
    func markSaved(_ text: String) {
        savedText = text
        isPendingNewFile = false
        diskDate = Self.modificationDate(fileURL)
        isDirty = editor.text != text
        refreshInfo()
    }

    // MARK: Images and attachments

    /// Where pasted images go. A single-file item is first converted into an item folder (after asking).
    func imageDestination() throws -> ImageDestination {
        guard let ws = workspace else { throw PlannerError.Invalid(msg: "No repo is open.") }
        if ws.isSpec(path) { return ImageDestination(repo: ws.repo, mdPath: path, isSpec: true) }
        guard ws.isFolderItem(self) else {
            guard ws.offerConversion(self, reason: "Images are stored in the item's own images folder.") else {
                throw PlannerError.Invalid(msg: "Images need an item folder. Use Item › Convert to Item Folder first.")
            }
            return ImageDestination(repo: ws.repo, mdPath: path, isSpec: false)
        }
        return ImageDestination(repo: ws.repo, mdPath: path, isSpec: false)
    }

    /// After images were added: list them in the front matter (an undoable edit in the editor).
    func imagesChanged() {
        workspace?.attachmentsVersion += 1
        guard let ws = workspace, ws.isFolderItem(self), info.present || info.id != nil else { return }
        guard let r = try? ws.repo.syncAttachmentsInText(mdPath: path, text: editor.text), r.changed else { return }
        editor.replaceText(with: r.text, actionName: "Update Attachments")
    }
}

