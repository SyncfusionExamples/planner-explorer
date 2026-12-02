// SPDX-License-Identifier: Apache-2.0
import AppKit
import Combine
import MarkdownCore

/// Source shows the editor, Preview the rendered page, and Split both side by side (FEAT-0020).
enum EditorMode: String {
    case source, split, preview
    var showsEditor: Bool { self != .preview }
    var showsPreview: Bool { self != .source }
}

extension ItemSummary {
    /// A bug whose steps to reproduce no longer fail (FEAT-0024).
    var isVerifiedBug: Bool { itemType == .bug && (status == "verified" || verified == true) }
}

extension FrontMatterInfo {
    var isVerifiedBug: Bool { itemType == .bug && (status == "verified" || verified == true) }
}

/// One open repo in one window: its planner folders and items, open tabs, the sidebar and the Claude panel.
/// Everything about folders, items, ids and attachments is decided by the Rust core (`PlannerRepo`).
@MainActor
final class Workspace: ObservableObject {
    let repo: PlannerRepo
    let rootURL: URL

    // Sidebar
    @Published private(set) var folders: [FolderNode] = []
    /// The repo's spec.md files (FEAT-0018): its own first, then those of component folders.
    @Published private(set) var specs: [SpecFile] = []
    @Published var selectedFolder: String? { didSet { if oldValue != selectedFolder { folderSelectionChanged() } } }
    @Published private(set) var items: [ItemSummary] = []
    @Published var filterText = "" { didSet { windowController?.findBar.searchText = filterText } }
    @Published private(set) var duplicates: [DuplicateId] = []
    /// Items selected in the sidebar list (⌘-click or ⇧-click selects several, FEAT-0016).
    @Published var selectedItemPaths: Set<String> = []
    @Published var lastError: String?

    // Tabs and panels
    @Published var tabs: [Document] = []
    @Published var selectedID: UUID? { didSet { if oldValue != selectedID { selectionChanged(from: oldValue) } } }
    @Published var mode: EditorMode = .source
    @Published var outline: [MarkdownEditing.Heading] = []
    @Published var showFindBar = false
    @Published var findShowsReplace = false
    @Published var sidebarVisible = true
    @Published var chatVisible = false

    /// All / Open / Done, remembered per repo (in the core's per-repo preferences).
    @Published var itemFilter: ItemFilter = .all {
        didSet { if oldValue != itemFilter { try? setRepoFilter(root: rootURL.path, filter: itemFilter) } }
    }
    /// Bumped when attachments change, so open Attachments tabs reload.
    @Published var attachmentsVersion = 0
    /// Diagrams (Mermaid, SVG) the preview drew, after its last render.
    @Published var previewDiagramCount = 0

    weak var windowController: WorkspaceWindowController?
    /// The OpenRouter assistant for this window.
    lazy var chat = AssistantModel(workspace: self)

    private var outlineWork: DispatchWorkItem?
    private var cancellables = Set<AnyCancellable>()
    /// Picks up changes made outside the app (Finder moves, git, editors) without pressing Refresh.
    private var watcher: RepoWatcherHandle?

    init(root: URL) throws {
        repo = try PlannerRepo.open(root: root.path)
        rootURL = URL(fileURLWithPath: repo.root(), isDirectory: true)
        itemFilter = repoFilter(root: rootURL.path)
        refresh()
        AppSettings.shared.$showOtherFolders.dropFirst().sink { [weak self] _ in self?.objectWillChange.send() }.store(in: &cancellables)
        watcher = RepoWatcherHandle(root: rootURL) { [weak self] _ in self?.checkExternalChanges() }
        watcher?.start()
    }

    func stopWatching() { watcher?.stop(); watcher = nil }

    var repoName: String { rootURL.lastPathComponent }
    var selected: Document? { tabs.first { $0.id == selectedID } }
    var title: String { selected?.displayName ?? repoName }

    func url(for path: String) -> URL { rootURL.appendingPathComponent(path) }
    func relativePath(_ url: URL) -> String { FileIndex.relativePath(url, root: rootURL) }

    // MARK: Folders

    /// Folders shown in the sidebar: everything (others greyed out), or planner folders and their parents only.
    var visibleFolders: [FolderNode] {
        if AppSettings.shared.showOtherFolders { return folders }
        var keep = Set<String>()
        for f in folders where f.isPlanner {
            keep.insert(f.relPath)
            var parent = f.parent
            while let p = parent { keep.insert(p); parent = folders.first { $0.relPath == p }?.parent }
        }
        return folders.filter { keep.contains($0.relPath) }
    }

    var plannerFolders: [FolderNode] { folders.filter(\.isPlanner) }

    func folder(_ rel: String?) -> FolderNode? { folders.first { $0.relPath == rel } }

    /// Rescans the repo (folders, items of the selected folder, duplicate ids).
    func refresh() {
        let scan = repo.scan()
        if scan.folders != folders { folders = scan.folders }
        if scan.specs != specs { specs = scan.specs }
        // Agent instructions written by an older Planner are upgraded (only the app-owned block changes).
        for f in plannerFolders where repo.instructionsOutdated(folder: f.relPath) {
            try? repo.writeInstructions(folder: f.relPath)
        }
        if selectedFolder == nil || folder(selectedFolder) == nil {
            selectedFolder = repo.defaultFolder() ?? plannerFolders.first?.relPath
        } else {
            loadItems()
        }
        let d = repo.duplicateIds()
        if d != duplicates { duplicates = d }
    }

    private func folderSelectionChanged() {
        selectedItemPaths = []
        guard let rel = selectedFolder, let f = folder(rel), f.isPlanner else { items = []; return }
        if AppSettings.shared.autoAssignIDs { assignMissingIDs(in: rel, quiet: true) }
        loadItems()
    }

    func loadItems() {
        guard let rel = selectedFolder, folder(rel)?.isPlanner == true else { if !items.isEmpty { items = [] }; return }
        do {
            let fresh = try repo.listItems(folder: rel)
            if fresh != items { items = fresh }
        } catch { items = []; report(error) }
        // Moved, renamed or deleted items drop out of a multiple selection.
        let valid = Set(items.map(\.mdPath))
        if !selectedItemPaths.isSubset(of: valid) { selectedItemPaths.formIntersection(valid) }
    }

    /// Items after the Open / Done filter (FEAT-0010), before the text filter.
    var statusFilteredItems: [ItemSummary] {
        switch itemFilter {
        case .all: return items
        case .open: return items.filter { !itemIsFinished(item: $0) }
        case .done: return items.filter { itemIsFinished(item: $0) }
        }
    }

    var filteredItems: [ItemSummary] {
        let q = filterText.trimmingCharacters(in: .whitespaces).lowercased()
        let base = statusFilteredItems
        guard !q.isEmpty else { return base }
        return base.filter { i in
            i.title.lowercased().contains(q) || (i.id?.lowercased().contains(q) ?? false) || (i.status?.contains(q) ?? false)
                || ((try? String(contentsOf: url(for: i.mdPath), encoding: .utf8))?.lowercased().contains(q) ?? false)
        }
    }

    /// Gives items in a folder their ids and missing front matter. Open, unsaved items are saved first.
    func assignMissingIDs(in folder: String, quiet: Bool = false) {
        for doc in tabs where doc.isDirty && doc.path.hasPrefix(folder + "/") { doc.save() }
        do {
            let changed = try repo.assignMissingIds(folder: folder)
            for path in changed { reloadOpenDocument(path) }
            if !changed.isEmpty {
                duplicates = repo.duplicateIds()
                if !quiet { windowController?.flash("Assigned ids to \(changed.count) item\(changed.count == 1 ? "" : "s").") }
            } else if !quiet {
                windowController?.flash("Every item already has an id.")
            }
        } catch { report(error) }
    }

    /// New Folder: a planner folder whose kind comes from its name unless chosen.
    func newFolder(parent: String? = nil) {
        guard let choice = Prompts.newFolder(parent: parent) else { return }
        do {
            let made: [FolderNode]
            if choice.withSubfolders {
                made = try repo.createFolderTree(parent: parent, name: choice.name, withSubfolders: true)
            } else {
                made = [try repo.createFolder(parent: parent, name: choice.name, kind: choice.kind)]
            }
            refresh()
            guard let top = made.first else { return }
            selectedFolder = top.relPath
            let subs = made.dropFirst().map(\.name).joined(separator: " and ")
            windowController?.flash("Created “\(top.relPath)”" + (subs.isEmpty ? " (\(top.kind.label.lowercased()))" : " with \(subs) sub-folders") + " and agent instructions.")
        } catch { report(error) }
    }

    /// Makes an ordinary folder a planner folder.
    func adoptFolder(_ rel: String) {
        let node = folder(rel)
        let parent = node?.parent
        do {
            let created = try repo.createFolder(parent: parent, name: node?.name ?? (rel as NSString).lastPathComponent, kind: nil)
            refresh()
            selectedFolder = created.relPath
        } catch { report(error) }
    }

    func setFolderKind(_ rel: String, _ kind: FolderKind) {
        do { _ = try repo.setFolderKind(folder: rel, kind: kind); refresh() } catch { report(error) }
    }

    func writeInstructions(_ rel: String) {
        do {
            try repo.writeInstructions(folder: rel)
            refresh()
            windowController?.flash("Updated AGENTS.md and CLAUDE.md in “\(rel)”.")
        } catch { report(error) }
    }

    // MARK: Items

    /// New Feature / New Bug / New Task (rule 4.1): the item always goes in the matching type folder of the `.plans/`
    /// the selection belongs to (a component's own `.plans/`, else the repo's), whatever is selected. A missing type
    /// folder is created without asking; a missing `.plans/` is created by Set Up first, with a one-line notice.
    func newItem(type requested: ItemType? = nil, in folderRel: String? = nil) {
        let selection = folderRel ?? selected?.path ?? selectedFolder
        let type: ItemType
        let title: String
        if let requested {
            let target = repo.targetFolderForNew(selection: selection, itemType: requested)
            guard let (t, _) = Prompts.newItem(target: target.folder, allowed: [requested], preferred: requested) else { return }
            (type, title) = (requested, t)
        } else {
            guard let (t, chosen) = Prompts.newItem(target: nil, allowed: ItemType.allCases, preferred: nil) else { return }
            (type, title) = (chosen, t)
        }
        do {
            let result = try repo.createItemFor(itemType: type, title: title, selection: selection)
            refresh()
            if selectedFolder != result.item.folder { selectedFolder = result.item.folder } else { loadItems() }
            if let notice = result.notice { windowController?.flash(notice) }
            if let doc = open(result.item.mdPath) {
                // Put the caret in the Summary section, ready to type.
                if let r = doc.text.range(of: "## Summary\n\n") {
                    let loc = doc.text.utf16.distance(from: doc.text.utf16.startIndex, to: r.upperBound.samePosition(in: doc.text.utf16) ?? doc.text.utf16.startIndex)
                    doc.editor.textView.setSelectedRange(NSRange(location: loc, length: 0))
                }
            }
        } catch { report(error) }
    }

    func item(at path: String) -> ItemSummary? {
        items.first { $0.mdPath == path } ?? (try? repo.item(mdPath: path))
    }

    func isFolderItem(_ doc: Document) -> Bool {
        (try? repo.item(mdPath: doc.path))?.itemDir != nil
    }

    /// Asks to move a single-file item into its own folder. Returns true when it was converted.
    func offerConversion(_ doc: Document, reason: String) -> Bool {
        guard Prompt.confirm("Convert “\(doc.title)” to an item folder?",
                             message: "\(reason) The file moves to <ID>-<title>/README.md and relative links are updated.",
                             ok: "Convert") else { return false }
        return convertToFolder(doc.path) != nil
    }

    @discardableResult
    func convertToFolder(_ path: String) -> String? {
        let doc = documentFor(path)
        if let doc, doc.isDirty { doc.save() }
        do {
            let item = try repo.convertToFolder(mdPath: path)
            if let doc, let text = try? String(contentsOf: url(for: item.mdPath), encoding: .utf8) { doc.moved(to: item.mdPath, text: text) }
            loadItems()
            duplicates = repo.duplicateIds()
            return item.mdPath
        } catch { report(error); return nil }
    }

    func setStatus(_ path: String, _ status: String) {
        if let doc = documentFor(path) {
            doc.editor.replaceText(with: applyStatusInText(text: doc.text, status: status), actionName: "Set Status")
            doc.save()
        } else {
            do { _ = try repo.setStatus(mdPath: path, status: status) } catch { report(error) }
        }
        loadItems()
    }

    /// Approves an item for implementation, or withdraws approval (FEAT-0012). Only people approve; agents
    /// implement approved items only (AGENTS.md section 4).
    func setApproved(_ path: String, _ approved: Bool) {
        if let doc = documentFor(path) {
            guard !doc.inReview else { NSSound.beep(); return }
            doc.editor.replaceText(with: setApprovedInText(text: doc.text, approved: approved), actionName: approved ? "Approve" : "Withdraw Approval")
            doc.save()
        } else {
            do { _ = try repo.setApproved(mdPath: path, approved: approved) } catch { report(error) }
        }
        loadItems()
        windowController?.flash(approved ? "Approved for implementation." : "Approval withdrawn. Agents won't implement this item.")
    }

    /// Approves several items, or withdraws their approval, in one step (FEAT-0016). Items that already have that
    /// approval, have no type or are in a Claude review are skipped; the flash message says how many changed.
    func setApproved(paths: [String], _ approved: Bool) {
        let byPath = Dictionary(items.map { ($0.mdPath, $0) }, uniquingKeysWith: { a, _ in a })
        var changed = 0, inReview = 0
        for path in paths {
            guard let item = byPath[path], item.itemType != nil else { continue }
            if let doc = documentFor(path) {
                if doc.inReview { inReview += 1; continue }
                guard (doc.info.approved == true) != approved else { continue }
                doc.editor.replaceText(with: setApprovedInText(text: doc.text, approved: approved), actionName: approved ? "Approve" : "Withdraw Approval")
                doc.save()
            } else {
                guard itemIsApproved(item: item) != approved else { continue }
                do { _ = try repo.setApproved(mdPath: path, approved: approved) } catch { report(error); continue }
            }
            changed += 1
        }
        loadItems()
        let noun = changed == 1 ? "item" : "items"
        var msg = approved ? "Approved \(changed) \(noun) for implementation." : "Withdrew approval for \(changed) \(noun)."
        if changed == 0 { msg = approved ? "Those items were already approved." : "None of those items were approved." }
        if inReview > 0 { msg += " Skipped \(inReview) in an assistant review." }
        windowController?.flash(msg)
    }

    /// Marks bugs as verified (`status: verified`, `fix: fixed`, `verified: yes`), or back to `fixed` (FEAT-0024).
    /// Features, untyped items, bugs that already have that state and bugs in a Claude review are skipped.
    func setVerified(paths: [String], _ verified: Bool) {
        let byPath = Dictionary(items.map { ($0.mdPath, $0) }, uniquingKeysWith: { a, _ in a })
        var changed = 0, inReview = 0
        for path in paths {
            guard let item = byPath[path], item.itemType == .bug, item.isVerifiedBug != verified else { continue }
            let status = verified ? "verified" : "fixed"
            if let doc = documentFor(path) {
                if doc.inReview { inReview += 1; continue }
                doc.editor.replaceText(with: applyStatusInText(text: doc.text, status: status), actionName: verified ? "Mark as Verified" : "Mark as Not Verified")
                doc.save()
            } else {
                do { _ = try repo.setStatus(mdPath: path, status: status) } catch { report(error); continue }
            }
            changed += 1
        }
        loadItems()
        let noun = changed == 1 ? "bug" : "bugs"
        var msg: String
        if paths.count == 1 && changed == 1 {
            msg = verified ? "Marked as verified." : "Marked as fixed, not verified."
        } else {
            msg = verified ? "Marked \(changed) \(noun) as verified." : "Marked \(changed) \(noun) as not verified."
        }
        if changed == 0 && inReview == 0 { msg = verified ? "No unverified bugs to mark." : "None of those bugs were verified." }
        if inReview > 0 { msg += " Skipped \(inReview) in an assistant review." }
        windowController?.flash(msg)
    }

    /// Sets the priority of several items at once (FEAT-0016).
    func setPriority(paths: [String], _ priority: String) {
        for path in paths { setPriority(path, priority) }
    }

    /// Sets `implementation` (features) or `fix` / `verified` (bugs).
    func setProgressField(_ path: String, _ key: String, _ value: String) {
        if let doc = documentFor(path) {
            doc.editor.replaceText(with: setFieldInText(text: doc.text, key: key, value: value), actionName: "Set \(key.capitalized)")
            doc.save()
        } else {
            do { _ = try repo.setProgressField(mdPath: path, key: key, value: value) } catch { report(error) }
        }
        loadItems()
    }

    func setPriority(_ path: String, _ priority: String) {
        if let doc = documentFor(path) {
            doc.editor.replaceText(with: setFieldInText(text: doc.text, key: "priority", value: priority), actionName: "Set Priority")
            doc.save()
        } else {
            do { _ = try repo.setPriority(mdPath: path, priority: priority) } catch { report(error) }
        }
        loadItems()
    }

    /// Gives a duplicate a new id (the newer of the two keeps nothing of the old id).
    func renumber(_ path: String) {
        let doc = documentFor(path)
        if let doc, doc.isDirty { doc.save() }
        do {
            let item = try repo.renumber(mdPath: path)
            if let doc, let text = try? String(contentsOf: url(for: item.mdPath), encoding: .utf8) { doc.moved(to: item.mdPath, text: text) }
            refresh()
            windowController?.flash("New id: \(item.id ?? "?").")
        } catch { report(error) }
    }

    /// Fixes every duplicate id by giving all but the oldest item a new id.
    func fixDuplicates() {
        for d in duplicates { for path in d.mdPaths.dropFirst() { renumber(path) } }
        duplicates = repo.duplicateIds()
    }

    // MARK: Attachments

    func attachments(of doc: Document) -> [AttachmentInfo] {
        (try? repo.listAttachments(mdPath: doc.path)) ?? []
    }

    /// Copies files into the item's or spec's `images/` (images) or `attachments/` (everything else) and lists them.
    /// Types outside the accepted list are added as kind `other` after a confirmation. With `insertLinks` (the editor
    /// had focus), a link to each file is inserted at the caret.
    @discardableResult
    func addAttachments(_ urls: [URL], to doc: Document, insertLinks: Bool = false, flashResult: Bool = true) -> [AddedAttachment] {
        guard !urls.isEmpty, !doc.inReview else { return [] }
        let spec = isSpec(doc.path)
        if !spec && !isFolderItem(doc) {
            guard offerConversion(doc, reason: "Attachments are stored in the item's own folder.") else { return [] }
        }
        // Save first: for items the core updates README.md's attachments list.
        if doc.isDirty { doc.save() }
        var added: [AddedAttachment] = []
        for u in urls {
            var isDir: ObjCBool = false
            guard FileManager.default.fileExists(atPath: u.path, isDirectory: &isDir), !isDir.boolValue else {
                report(PlannerError.Invalid(msg: "“\(u.lastPathComponent)” is a folder. Zip it first, then attach the zip file."))
                continue
            }
            if needsAttachmentConfirmation(fileName: u.lastPathComponent),
               !TestHooks.isUITest,
               !Prompt.confirm("Attach “\(u.lastPathComponent)”?", message: "This file type isn't one the assistant can read. It is stored as kind “other”.", ok: "Attach") {
                continue
            }
            do { added.append(try repo.addAttachment(mdPath: doc.path, sourcePath: u.path)) } catch { report(error) }
        }
        if !spec { reloadOpenDocument(doc.path) }
        if insertLinks, !added.isEmpty {
            doc.editor.insertAtCaret(added.map(\.markdown).joined(separator: "\n"))
        }
        attachmentsVersion += 1
        objectWillChange.send()
        loadItems()
        if flashResult, !added.isEmpty { windowController?.flash("Attached \(added.count) file\(added.count == 1 ? "" : "s").") }
        return added
    }

    func pickAttachments(for doc: Document) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.message = "Choose files to attach to \(doc.displayName). Images go in images/, other files in attachments/."
        panel.prompt = "Attach"
        guard let window = windowController?.window else { return }
        panel.beginSheetModal(for: window) { [weak self] resp in
            guard resp == .OK else { return }
            self?.addAttachments(panel.urls, to: doc)
        }
    }

    func removeAttachment(_ file: String, from doc: Document) {
        guard Prompt.confirm("Remove “\((file as NSString).lastPathComponent)”?",
                             message: "The file is deleted from the item's folder. You can get it back from git if it was committed.",
                             ok: "Remove", destructive: true) else { return }
        if doc.isDirty { doc.save() }
        do { _ = try repo.removeAttachment(mdPath: doc.path, file: file) } catch { report(error); return }
        reloadOpenDocument(doc.path)
        attachmentsVersion += 1
    }

    func setAttachmentDescription(_ file: String, of doc: Document) {
        let current = attachments(of: doc).first { $0.file == file }?.description ?? ""
        guard let desc = Prompt.text(title: "Describe “\((file as NSString).lastPathComponent)”", message: "Agents read this description to decide whether the file is relevant.", initial: current, allowEmpty: true) else { return }
        if doc.isDirty { doc.save() }
        do { try repo.setAttachmentDescription(mdPath: doc.path, file: file, description: desc) } catch { report(error) }
        reloadOpenDocument(doc.path)
        attachmentsVersion += 1
    }

    /// Brings the item's `attachments:` list in step with its folders (an undoable edit when the item is open).
    func syncAttachments(_ doc: Document) {
        do {
            let r = try repo.syncAttachmentsInText(mdPath: doc.path, text: doc.text)
            if r.changed {
                doc.editor.replaceText(with: r.text, actionName: "Update Attachments")
                doc.save()
            }
        } catch { report(error) }
        objectWillChange.send()
        loadItems()
    }

    // MARK: Tabs

    /// Opens a file in a new tab, or switches to its tab if it's already open.
    @discardableResult
    func open(_ path: String, select: Bool = true) -> Document? {
        if let existing = documentFor(path) {
            if select { selectedID = existing.id }
            return existing
        }
        guard let data = try? Data(contentsOf: url(for: path)) else { NSSound.beep(); return nil }
        let text = String(data: data, encoding: .utf8) ?? String(decoding: data, as: UTF8.self)
        let doc = Document(path: path, text: text, workspace: self)
        add(doc, select: select)
        return doc
    }

    func add(_ doc: Document, select: Bool = true) {
        doc.workspace = self
        if let sel = selected, let i = tabs.firstIndex(where: { $0.id == sel.id }) {
            tabs.insert(doc, at: i + 1)
        } else {
            tabs.append(doc)
        }
        if select { selectedID = doc.id }
        AppDelegate.shared?.scheduleSessionSave()
    }

    /// Closes a tab, saving first.
    @discardableResult
    func close(_ doc: Document) -> Bool {
        if !doc.inReview, doc.isDirty, !doc.save() {
            selectedID = doc.id
            return false
        }
        removeTab(doc)
        return true
    }

    func removeTab(_ doc: Document) {
        guard let i = tabs.firstIndex(where: { $0.id == doc.id }) else { return }
        tabs.remove(at: i)
        if selectedID == doc.id {
            selectedID = tabs.isEmpty ? nil : tabs[min(i, tabs.count - 1)].id
        }
        AppDelegate.shared?.scheduleSessionSave()
    }

    func selectNextTab(_ delta: Int) {
        guard !tabs.isEmpty else { return }
        let i = tabs.firstIndex { $0.id == selectedID } ?? 0
        selectedID = tabs[(i + delta + tabs.count) % tabs.count].id
    }

    private func selectionChanged(from old: UUID?) {
        if let old, let prev = tabs.first(where: { $0.id == old }) { prev.save() }
        AppDelegate.shared?.scheduleSessionSave()
        updateOutline(immediately: true)
        windowController?.selectedDocumentChanged()
    }

    @discardableResult
    func saveAll() -> Bool {
        var firstFailure: Document?
        for doc in tabs where doc.isDirty && !doc.inReview {
            if !doc.save(), firstFailure == nil { firstFailure = doc }
        }
        if let doc = firstFailure {
            selectedID = doc.id
            return false
        }
        return true
    }

    /// Saves everything before quitting or closing the window.
    func prepareToClose() -> Bool {
        guard saveAll() else { return false }
        chat.stopAll()
        return true
    }

    func documentFor(_ path: String) -> Document? { tabs.first { $0.path == path } }

    /// Picks up a file the app (or the assistant) just wrote. With unsaved edits it is left alone, or, with
    /// `askIfDirty`, the user chooses: reload and lose the edits, or keep them (the new text stays on disk, and
    /// the next save asks before overwriting it).
    func reloadOpenDocument(_ path: String, askIfDirty: Bool = false) {
        guard let doc = documentFor(path), !doc.inReview, let text = try? String(contentsOf: url(for: path), encoding: .utf8) else { return }
        if doc.isDirty {
            guard askIfDirty else { return }
            let alert = NSAlert()
            alert.messageText = "The assistant changed “\(doc.displayName)”, which has unsaved edits."
            alert.informativeText = "Reload it and lose your edits, or keep your edits? If you keep them, the assistant's change stays on disk until you save."
            alert.addButton(withTitle: "Keep My Edits")
            alert.addButton(withTitle: "Reload").hasDestructiveAction = true
            guard alert.runModal() == .alertSecondButtonReturn else { return }
        }
        doc.reload(with: text)
    }

    /// The app became active again: pick up files changed outside (git pull, an editor, a Claude Code session).
    func checkExternalChanges() {
        reconcileTabs()
        refresh()
    }

    /// Open tabs whose file was moved or deleted outside the app: follow the item to its new place (found by its
    /// id), or close the tab. Tabs whose file changed are reloaded when they have no unsaved edits.
    func reconcileTabs() {
        var byID: [String: String]?
        for doc in tabs where !doc.isPendingNewFile && !doc.inReview {
            if FileManager.default.fileExists(atPath: doc.fileURL.path) {
                doc.reloadIfChangedOnDisk()
                continue
            }
            if byID == nil {
                var map: [String: String] = [:]
                for f in plannerFolders {
                    for item in (try? repo.listItems(folder: f.relPath)) ?? [] { if let id = item.id { map[id] = item.mdPath } }
                }
                byID = map
            }
            if let id = doc.info.id, let newPath = byID?[id], documentFor(newPath) == nil {
                doc.relocate(to: newPath)
            } else if !doc.isDirty {
                removeTab(doc)
            } else {
                windowController?.flash("“\(doc.path)” was moved or deleted outside Planner Explorer. Save to keep your version there.", isError: true)
            }
        }
    }

    // MARK: Moving

    /// Moves a folder into another folder (or to the top of the repo). Open tabs inside it follow.
    func moveFolder(_ rel: String, into parent: String?) {
        guard rel != parent else { return }
        for doc in tabs where doc.path.hasPrefix(rel + "/") && doc.isDirty { doc.save() }
        do {
            let node = try repo.moveFolder(folder: rel, newParent: parent)
            guard node.relPath != rel else { return }
            for doc in tabs where doc.path.hasPrefix(rel + "/") {
                doc.relocate(to: node.relPath + doc.path.dropFirst(rel.count))
            }
            refresh()
            selectedFolder = node.relPath
            windowController?.flash("Moved “\(rel)” to “\(node.relPath)”.")
        } catch { report(error) }
    }

    /// Moves an item into another planner folder. An open tab follows it.
    func moveItem(_ path: String, to folderRel: String) {
        let doc = documentFor(path)
        if let doc, doc.isDirty { doc.save() }
        do {
            let item = try repo.moveItem(mdPath: path, folder: folderRel)
            guard item.mdPath != path else { return }
            doc?.relocate(to: item.mdPath)
            refresh()
            windowController?.flash("Moved \(item.id ?? item.title) to “\(folderRel)”.")
        } catch { report(error) }
    }

    // MARK: Document callbacks

    func documentTextChanged(_ doc: Document) {
        if doc.id == selectedID { updateOutline(); windowController?.findBar.textChanged(); windowController?.selectedTextChanged() }
    }

    func documentTitleChanged(_ doc: Document) {
        objectWillChange.send()
        windowController?.updateTitle()
    }

    func documentSaved(_ doc: Document) {
        if let i = items.firstIndex(where: { $0.mdPath == doc.path }), let fresh = try? repo.item(mdPath: doc.path) {
            items[i] = fresh
        }
    }

    func updateOutline(immediately: Bool = false) {
        outlineWork?.cancel()
        guard let doc = selected else { outline = []; return }
        let work = DispatchWorkItem { [weak self, weak doc] in
            guard let self, let doc else { return }
            let text = doc.text
            DispatchQueue.global(qos: .userInitiated).async {
                let hs = MarkdownEditing.headings(in: text)
                DispatchQueue.main.async { if self.outline != hs { self.outline = hs } }
            }
        }
        outlineWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + (immediately ? 0 : 0.4), execute: work)
    }

    // MARK: Errors

    func report(_ error: Error) {
        let msg = errorMessage(error)
        lastError = msg
        windowController?.flash(msg, isError: true)
    }

    // MARK: Session

    func sessionState(frame: String?) -> WindowSession {
        saveAll()
        return WindowSession(root: rootURL.path, tabs: tabs.filter { !$0.isPendingNewFile }.map(\.path),
                             selectedIndex: tabs.firstIndex { $0.id == selectedID } ?? 0, selectedFolder: selectedFolder,
                             sidebarVisible: sidebarVisible, chatVisible: chatVisible, mode: mode.rawValue, frame: frame)
    }
}

extension PlannerError {
    var message: String {
        switch self {
        case .Io(let m), .InvalidName(let m), .NotFound(let m), .AlreadyExists(let m), .Invalid(let m): return m
        }
    }
}

/// A readable message for any error (core errors carry their own text).
func errorMessage(_ error: Error) -> String {
    (error as? PlannerError)?.message ?? error.localizedDescription
}

extension FolderKind {
    var label: String {
        switch self {
        case .features: return "Features"
        case .bugs: return "Bugs"
        case .tasks: return "Tasks"
        case .mixed: return "Mixed"
        case .other: return "Other"
        }
    }

    /// The sidebar icon: a distinct symbol and colour for each kind of planner folder.
    var symbol: String {
        switch self {
        case .features: return "lightbulb.fill"
        case .bugs: return "ladybug.fill"
        case .tasks: return "checklist"
        case .mixed: return "square.stack.3d.up.fill"
        case .other: return "folder"
        }
    }

    /// Mirrors the core's rule: features, bugs and tasks folders take their own type, mixed folders any.
    func accepts(_ t: ItemType) -> Bool {
        switch self {
        case .features: return t == .feature
        case .bugs: return t == .bug
        case .tasks: return t == .task
        case .mixed: return true
        case .other: return false
        }
    }

    var color: NSColor {
        switch self {
        case .features: return .systemYellow
        case .bugs: return .systemRed
        case .tasks: return .systemTeal
        case .mixed: return .systemPurple
        case .other: return .tertiaryLabelColor
        }
    }
}

extension FolderKind {
    /// The kind of a folder for just `t`.
    init(_ t: ItemType) {
        switch t {
        case .feature: self = .features
        case .bug: self = .bugs
        case .task: self = .tasks
        }
    }
}

extension ItemType: @retroactive CaseIterable {
    public static var allCases: [ItemType] { [.feature, .bug, .task] }

    var label: String {
        switch self {
        case .feature: return "Feature"
        case .bug: return "Bug"
        case .task: return "Task"
        }
    }
    var symbol: String {
        switch self {
        case .feature: return "lightbulb"
        case .bug: return "ladybug"
        case .task: return "checklist"
        }
    }
    var color: NSColor {
        switch self {
        case .feature: return .systemYellow
        case .bug: return .systemRed
        case .task: return .systemTeal
        }
    }
    /// The name of a folder for this type.
    var folderName: String {
        switch self {
        case .feature: return "features"
        case .bug: return "bugs"
        case .task: return "tasks"
        }
    }
}

extension Array {
    var nonEmpty: [Element]? { isEmpty ? nil : self }
}

extension AttachmentKind {
    var symbol: String {
        switch self {
        case .image: return "photo"
        case .word: return "doc.richtext"
        case .excel: return "tablecells"
        case .powerPoint: return "rectangle.on.rectangle"
        case .pdf: return "doc.text.fill"
        case .markdown: return "text.document"
        case .archive: return "doc.zipper"
        case .text: return "doc.plaintext"
        case .log: return "list.bullet.rectangle"
        case .other: return "paperclip"
        }
    }
}

/// Small modal prompts.
enum Prompt {
    @MainActor
    static func text(title: String, message: String, initial: String, allowEmpty: Bool = false) -> String? {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.addButton(withTitle: "OK")
        alert.addButton(withTitle: "Cancel")
        let field = NSTextField(string: initial)
        field.frame = NSRect(x: 0, y: 0, width: 320, height: 24)
        alert.accessoryView = field
        alert.window.initialFirstResponder = field
        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        let v = field.stringValue.trimmingCharacters(in: .whitespaces)
        return v.isEmpty && !allowEmpty ? nil : v
    }

    @MainActor
    static func error(_ message: String) {
        let alert = NSAlert()
        alert.messageText = message
        alert.runModal()
    }

    @MainActor
    static func confirm(_ title: String, message: String = "", ok: String = "OK", destructive: Bool = false) -> Bool {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.addButton(withTitle: ok).hasDestructiveAction = destructive
        alert.addButton(withTitle: "Cancel")
        return alert.runModal() == .alertFirstButtonReturn
    }
}

/// Prompts for new folders and items.
enum Prompts {
    /// Name and kind (nil = decide from the name) of a new planner folder.
    struct NewFolderChoice { var name: String; var kind: FolderKind?; var withSubfolders: Bool }

    /// Name, kind (nil = decide from the name) and whether to create `plans` and `bugs` inside it (on by default).
    @MainActor
    static func newFolder(parent: String?) -> NewFolderChoice? {
        let alert = NSAlert()
        alert.messageText = "New Planner Folder"
        alert.informativeText = "Conventional names set the kind automatically: bugs, issues and bug reports hold bugs; features, plans and specs hold features; backlog and tickets hold both."
            + (parent.map { "\n\nInside “\($0)”." } ?? "")
        alert.addButton(withTitle: "Create")
        alert.addButton(withTitle: "Cancel")
        let name = NSTextField(string: "")
        name.placeholderString = "Folder name, e.g. planning"
        let subs = NSButton(checkboxWithTitle: "Create plans and bugs sub-folders", target: nil, action: nil)
        subs.state = UserDefaults.standard.object(forKey: "newFolder.subfolders") as? Bool == false ? .off : .on
        let kind = NSPopUpButton(frame: .zero, pullsDown: false)
        kind.addItems(withTitles: ["Automatic (from the name)", "Features", "Bugs", "Tasks", "Mixed"])
        let hint = NSTextField(labelWithString: "")
        hint.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        hint.textColor = .secondaryLabelColor
        let stack = NSStackView(views: [name, subs, kind, hint])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.frame = NSRect(x: 0, y: 0, width: 340, height: 110)
        name.widthAnchor.constraint(equalToConstant: 340).isActive = true
        let update = {
            let on = subs.state == .on
            kind.isEnabled = !on
            let n = name.stringValue.trimmingCharacters(in: .whitespaces)
            if on {
                hint.stringValue = "Creates \(n.isEmpty ? "the folder" : "“\(n)”") with plans (features), bugs and tasks inside it."
            } else {
                let k = kindForFolderName(name: name.stringValue).map(\.label) ?? "Mixed"
                hint.stringValue = kind.indexOfSelectedItem == 0 ? "Will hold: \(k)" : ""
            }
        }
        let observer = NotificationCenter.default.addObserver(forName: NSControl.textDidChangeNotification, object: name, queue: .main) { _ in MainActor.assumeIsolated { update() } }
        for control in [kind, subs] as [NSControl] {
            control.target = KindTarget.shared
            control.action = #selector(KindTarget.changed(_:))
        }
        KindTarget.shared.onChange = update
        update()
        alert.accessoryView = stack
        alert.window.initialFirstResponder = name
        defer { NotificationCenter.default.removeObserver(observer) }
        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        let n = name.stringValue.trimmingCharacters(in: .whitespaces)
        guard !n.isEmpty else { return nil }
        UserDefaults.standard.set(subs.state == .on, forKey: "newFolder.subfolders")
        let k: FolderKind? = [nil, .features, .bugs, .tasks, .mixed][kind.indexOfSelectedItem]
        return NewFolderChoice(name: n, kind: k, withSubfolders: subs.state == .on)
    }

    /// Title and type of a new item.
    @MainActor
    static func newItem(target: String?, allowed: [ItemType], preferred: ItemType?) -> (String, ItemType)? {
        let alert = NSAlert()
        let only = allowed.count == 1 ? allowed[0] : nil
        alert.messageText = only.map { "New \($0.label)" } ?? "New Item"
        alert.informativeText = (target.map { "In “\($0)”. " } ?? "In the matching folder of .plans/. ") + "It gets a new id (like FEAT-sweet-salmon-46TF) and its own folder for images and attachments."
        alert.addButton(withTitle: "Create")
        alert.addButton(withTitle: "Cancel")
        let title = NSTextField(string: "")
        title.setAccessibilityIdentifier("newItemTitle")
        title.placeholderString = only == .bug ? "What goes wrong, e.g. Crash when saving an empty file" : "Title"
        title.widthAnchor.constraint(equalToConstant: 320).isActive = true
        var views: [NSView] = [title]
        let type = NSPopUpButton(frame: .zero, pullsDown: false)
        if only == nil {
            type.addItems(withTitles: allowed.map(\.label))
            if let p = preferred, let i = allowed.firstIndex(of: p) { type.selectItem(at: i) }
            views.append(type)
        }
        let stack = NSStackView(views: views)
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.frame = NSRect(x: 0, y: 0, width: 320, height: only == nil ? 56 : 24)
        alert.accessoryView = stack
        alert.window.initialFirstResponder = title
        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        let t = title.stringValue.trimmingCharacters(in: .whitespaces)
        guard !t.isEmpty else { return nil }
        return (t, only ?? allowed[max(0, type.indexOfSelectedItem)])
    }
}

/// Target for the kind pop-up in the New Folder prompt.
@MainActor
final class KindTarget: NSObject {
    static let shared = KindTarget()
    var onChange: (() -> Void)?
    @objc func changed(_ sender: Any?) { onChange?() }
}
