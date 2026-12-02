// SPDX-License-Identifier: Apache-2.0
import AppKit
import SwiftUI
import Combine
import UniformTypeIdentifiers
import MarkdownCore

/// One main window: sidebar | tabs + editor/preview | assistant panel.
@MainActor
final class WorkspaceWindowController: NSWindowController, NSWindowDelegate, NSToolbarDelegate, NSMenuItemValidation, NSToolbarItemValidation {
    let workspace: Workspace
    let preview = PreviewController()
    let findBar: FindBarModel
    let container = EditorContainerView()
    private var splitController: NSSplitViewController!
    private var sidebarItem: NSSplitViewItem!
    private var chatItem: NSSplitViewItem!
    private var cancellables = Set<AnyCancellable>()
    private var modeControl: NSSegmentedControl?
    private var inlineButton: NSButton?
    private var previewDirtyWork: DispatchWorkItem?
    private var scrollSync: AnyCancellable?

    init(workspace: Workspace) {
        self.workspace = workspace
        self.findBar = FindBarModel()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1320, height: 840),
                              styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                              backing: .buffered, defer: false)
        window.minSize = NSSize(width: 640, height: 400)
        window.tabbingMode = .disallowed
        window.titleVisibility = .visible
        super.init(window: window)
        workspace.windowController = self
        findBar.windowController = self
        preview.workspace = workspace
        preview.onDiagramCount = { [weak workspace] n in workspace?.previewDiagramCount = n }
        window.delegate = self
        buildContent()
        buildToolbar()
        observe()
        updateTitle()
        window.setFrameAutosaveName("")
        if let size = LaunchFlags.uiTestWindowSize {
            window.setContentSize(NSSize(width: max(size.width, window.minSize.width), height: max(size.height, window.minSize.height)))
        }
        window.center()
        window.representedURL = workspace.rootURL
    }

    required init?(coder: NSCoder) { fatalError() }

    // MARK: Layout

    private func buildContent() {
        splitController = NSSplitViewController()
        let sidebarVC = NSHostingController(rootView: SidebarView(workspace: workspace))
        sidebarItem = NSSplitViewItem(sidebarWithViewController: sidebarVC)
        sidebarItem.minimumThickness = 240
        sidebarItem.maximumThickness = 480
        sidebarItem.canCollapse = true

        let contentVC = NSHostingController(rootView: ContentAreaView(workspace: workspace, controller: self, findBar: findBar))
        let contentItem = NSSplitViewItem(viewController: contentVC)
        contentItem.minimumThickness = 360

        let chatVC = NSHostingController(rootView: AssistantPanelView(model: workspace.chat, workspace: workspace))
        chatItem = NSSplitViewItem(inspectorWithViewController: chatVC)
        chatItem.minimumThickness = 300
        chatItem.maximumThickness = 640
        chatItem.canCollapse = true
        chatItem.isCollapsed = true

        splitController.splitViewItems = [sidebarItem, contentItem, chatItem]
        splitController.splitView.autosaveName = "WorkspaceSplit"
        window?.contentViewController = splitController
        window?.setContentSize(NSSize(width: 1320, height: 840))
        container.preview = preview.webView
    }

    private func observe() {
        AppSettings.shared.$inlineRendering.receive(on: RunLoop.main).sink { [weak self] _ in DispatchQueue.main.async { self?.updateInlineButton() } }.store(in: &cancellables)
        workspace.$tabs.sink { [weak self] _ in DispatchQueue.main.async { self?.selectedDocumentChanged() } }.store(in: &cancellables)
        workspace.$mode.dropFirst().sink { [weak self] _ in DispatchQueue.main.async { self?.modeChanged() } }.store(in: &cancellables)
        workspace.$sidebarVisible.dropFirst().sink { [weak self] v in self?.sidebarItem.animator().isCollapsed = !v }.store(in: &cancellables)
        workspace.$chatVisible.dropFirst().sink { [weak self] v in
            guard let self else { return }
            if v && false {
                // @Published delivers before the new value is stored, so reset on the next turn.
                DispatchQueue.main.async { self.workspace.chatVisible = false }
                return
            }
            self.chatItem.animator().isCollapsed = !v
        }.store(in: &cancellables)
        NotificationCenter.default.publisher(for: NSSplitView.didResizeSubviewsNotification, object: splitController.splitView)
            .sink { [weak self] _ in
                guard let self else { return }
                if self.workspace.sidebarVisible == self.sidebarItem.isCollapsed { self.workspace.sidebarVisible = !self.sidebarItem.isCollapsed }
                if self.workspace.chatVisible == self.chatItem.isCollapsed { self.workspace.chatVisible = !self.chatItem.isCollapsed }
            }.store(in: &cancellables)
        AppSettings.shared.objectWillChange.debounce(for: .milliseconds(100), scheduler: RunLoop.main)
            .sink { [weak self] in if self?.workspace.mode.showsPreview == true { self?.renderPreview(scrollLine: self?.splitScrollLine) } }.store(in: &cancellables)
        DistributedNotificationCenter.default().publisher(for: Notification.Name("AppleInterfaceThemeChangedNotification"))
            .delay(for: .milliseconds(200), scheduler: RunLoop.main)
            .sink { [weak self] _ in if self?.workspace.mode.showsPreview == true { self?.renderPreview(scrollLine: self?.splitScrollLine) } }.store(in: &cancellables)
    }

    var currentEditor: EditorController? { workspace.selected?.editor }

    func selectedDocumentChanged() {
        updateTitle()
        let doc = workspace.selected
        // While in review the diff view covers the editor; hide it so clicks and VoiceOver don't reach it.
        let wasHidden = container.isHidden
        container.isHidden = doc?.inReview == true && workspace.mode.showsEditor
        container.show(editor: doc?.editor, mode: workspace.mode, reattach: wasHidden && !container.isHidden)
        doc?.editor.setReadOnly(doc?.inReview == true)
        if workspace.mode.showsPreview { renderPreview(scrollLine: splitScrollLine) }
        updateScrollSync()
        findBar.refreshMatches(keepIndex: false)
        if workspace.mode.showsEditor { DispatchQueue.main.async { doc?.editor.focus() } }
        window?.toolbar?.validateVisibleItems()
    }

    func updateTitle() {
        guard let window else { return }
        let doc = workspace.selected
        window.title = doc.map { $0.displayName + ($0.isDirty ? " — Edited" : "") } ?? workspace.repoName
        window.subtitle = doc.map { workspace.repoName + " — " + $0.path } ?? workspace.rootURL.path.abbreviatingWithTildeInPath
    }

    // MARK: Source / Split / Preview

    /// ⌘/: Preview on or off. From Split it goes back to Source.
    @objc func togglePreview(_ sender: Any?) {
        setMode(workspace.mode == .source ? .preview : .source)
    }

    /// ⌃⌘/: the editor and the preview side by side (FEAT-0020), or back to Source.
    @objc func toggleSideBySide(_ sender: Any?) {
        setMode(workspace.mode == .split ? .source : .split)
    }

    /// Shows images, Mermaid diagrams and math blocks under their source in the editor (⌥⌘/).
    @objc func toggleInlineRendering(_ sender: Any?) {
        AppSettings.shared.inlineRendering.toggle()
        if workspace.mode == .preview && AppSettings.shared.inlineRendering { setMode(.source) }
    }

    private func updateInlineButton() {
        let on = AppSettings.shared.inlineRendering
        inlineButton?.state = on ? .on : .off
        inlineButton?.toolTip = on ? "Hide Images and Diagrams in the Editor (⌥⌘/)" : "Show Images and Diagrams in the Editor (⌥⌘/)"
    }

    private static let modeSegments: [EditorMode] = [.source, .split, .preview]

    @objc func modeSegmentChanged(_ sender: NSSegmentedControl) {
        let i = sender.selectedSegment
        guard Self.modeSegments.indices.contains(i) else { return }
        setMode(Self.modeSegments[i])
    }

    func setMode(_ mode: EditorMode) {
        guard mode != workspace.mode else { return }
        if mode.showsPreview, workspace.mode == .source {
            // Scroll the preview to the block at the caret (if visible) or the top of the viewport.
            if let ed = currentEditor {
                let caretLine = ed.caretLine()
                let top = ed.topVisibleLine()
                let visible = ed.visibleLineRange()
                let line = (visible.map { caretLine >= top && caretLine <= $0.upperBound - 40 } ?? false) ? caretLine : top
                pendingPreviewLine = mode == .split ? top : line
            }
            workspace.mode = mode
        } else if mode == .preview {
            // From Split the preview already follows the editor.
            workspace.mode = mode
        } else if workspace.mode == .preview {
            preview.topLine { [weak self] line in
                guard let self else { return }
                self.workspace.mode = mode
                if let ed = self.currentEditor, let saved = self.lastSourceTopLine, abs(saved - line) < 3 {
                    ed.scrollToLine(saved)
                } else {
                    self.currentEditor?.scrollToLine(line)
                }
            }
        } else {
            workspace.mode = mode
        }
    }

    private var pendingPreviewLine: Int?
    private var lastSourceTopLine: Int?

    private func modeChanged() {
        let mode = workspace.mode
        modeControl?.selectedSegment = Self.modeSegments.firstIndex(of: mode) ?? 0
        if mode == .preview { lastSourceTopLine = currentEditor?.topVisibleLine() }
        if mode.showsPreview, let line = pendingPreviewLine {
            renderPreview(scrollLine: line)
            pendingPreviewLine = nil
        }
        if !mode.showsEditor { workspace.showFindBar = false }
        container.show(editor: workspace.selected?.editor, mode: mode)
        container.isHidden = workspace.selected?.inReview == true && mode.showsEditor
        updateScrollSync()
        if mode.showsEditor { currentEditor?.focus() } else { window?.makeFirstResponder(preview.webView) }
        window?.toolbar?.validateVisibleItems()
    }

    func renderPreview(scrollLine: Int? = nil) {
        guard let doc = workspace.selected else { preview.render(text: "", scrollLine: nil); return }
        preview.render(text: doc.text, scrollLine: scrollLine)
    }

    /// In Split the preview is kept at the editor's top line.
    private var splitScrollLine: Int? { workspace.mode == .split ? currentEditor?.topVisibleLine() : nil }

    /// Typing in Split re-renders the preview shortly after the last keystroke.
    func selectedTextChanged() {
        guard workspace.mode == .split else { return }
        previewDirtyWork?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.workspace.mode == .split else { return }
            self.renderPreview(scrollLine: self.splitScrollLine)
        }
        previewDirtyWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2, execute: work)
    }

    /// In Split, scrolling the editor scrolls the preview to the same block.
    private func updateScrollSync() {
        scrollSync = nil
        guard workspace.mode == .split, let ed = currentEditor else { return }
        scrollSync = NotificationCenter.default.publisher(for: NSView.boundsDidChangeNotification, object: ed.scrollView.contentView)
            .throttle(for: .milliseconds(50), scheduler: RunLoop.main, latest: true)
            .sink { [weak self, weak ed] _ in
                guard let self, let ed, self.workspace.mode == .split, self.currentEditor === ed else { return }
                self.preview.scrollToLine(ed.topVisibleLine())
            }
    }

    // MARK: Format commands

    @objc func performFormatCommand(_ sender: Any?) {
        var raw: String?
        if let item = sender as? NSMenuItem { raw = item.representedObject as? String }
        if let item = sender as? NSToolbarItem { raw = item.itemIdentifier.rawValue.replacingOccurrences(of: "fmt.", with: "") }
        if let button = sender as? NSButton { raw = button.identifier?.rawValue }
        guard let raw, let cmd = FormatCommand(rawValue: raw), let ed = currentEditor else { return }
        if false {
            return
        }
        if !workspace.mode.showsEditor { setMode(.source) }
        ed.focus()
        ed.perform(cmd)
    }

    @objc func headingMenuAction(_ sender: NSMenuItem) {
        performFormatCommand(sender)
    }

    @objc func performTableOperation(_ sender: NSMenuItem) {
        guard let raw = sender.representedObject as? String, let op = EditorController.TableOp(rawValue: raw) else { return }
        currentEditor?.performTableOp(op)
    }

    /// Inserts a table from the toolbar's size menu; `representedObject` is "columns×rows" (rows include the header).
    @objc func insertTableOfSize(_ sender: NSMenuItem) {
        guard let size = sender.representedObject as? [Int], size.count == 2, let ed = currentEditor else { return }
        if !workspace.mode.showsEditor { setMode(.source) }
        ed.focus()
        ed.insertTable(rows: size[1] - 1, columns: size[0])
    }

    func pickImage() {
        guard let ed = currentEditor, let window else { return }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [.image]
        panel.message = "Choose images to add to the item. They are copied into its images folder."
        panel.beginSheetModal(for: window) { resp in
            guard resp == .OK else { return }
            ed.insertImageFiles(panel.urls)
        }
    }

    // MARK: Validation

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        let hasDoc = workspace.selected != nil
        let editable = hasDoc && workspace.selected?.inReview != true
        switch item.action {
        case #selector(setItemFilter(_:)):
            item.state = (item.representedObject as? String) == workspace.itemFilter.rawValue ? .on : .off
            return true
        case #selector(toggleFavoriteRepo(_:)):
            item.title = RepoLists.shared.isFavorite(workspace.rootURL.path) ? "Remove Repo from Favorites" : "Add Repo to Favorites"
            return true
        case #selector(toggleHideDone(_:)):
            item.state = workspace.itemFilter == .open ? .on : .off
            return true
        case #selector(toggleOtherFolders(_:)):
            item.state = AppSettings.shared.showOtherFolders ? .on : .off
            return true
        case #selector(newFeature(_:)), #selector(newBug(_:)), #selector(newTask(_:)):
            return !workspace.plannerFolders.isEmpty
        case #selector(assignMissingIDs(_:)), #selector(updateAgentInstructions(_:)):
            return workspace.folder(workspace.selectedFolder)?.isPlanner == true
        case #selector(exportPDF(_:)):
            return hasDoc && workspace.selected?.isPendingNewFile != true
        case #selector(toggleApproval(_:)):
            if let bulk = bulkApproval {
                item.title = bulk.approve ? "Approve \(bulk.paths.count) Items for Implementation" : "Withdraw Approval for \(bulk.paths.count) Items"
                return true
            }
            let approved = workspace.selected?.info.approved == true
            item.title = approved ? "Withdraw Approval" : "Approve for Implementation"
            return editable && workspace.selected?.info.itemType != nil && workspace.selected?.isPendingNewFile != true
        case #selector(toggleVerified(_:)):
            guard let t = verificationTarget else { item.title = "Mark as Verified"; return false }
            let n = t.paths.count
            item.title = n > 1 ? (t.verify ? "Mark \(n) Bugs as Verified" : "Mark \(n) Bugs as Not Verified") : (t.verify ? "Mark as Verified" : "Mark as Not Verified")
            return true
        case #selector(attachFiles(_:)):
            return editable && !(workspace.selected?.isPendingNewFile ?? true)
        case #selector(convertToItemFolder(_:)):
            return editable && workspace.selected.map { !workspace.isFolderItem($0) && !$0.isPendingNewFile } == true
        case #selector(runQuickAction(_:)):
            guard let raw = item.representedObject as? String, let a = QuickAction(rawValue: raw) else { return false }
            return !workspace.chat.isRunning && a.isAvailable(workspace)
        case #selector(performFormatCommand(_:)) where workspace.selected?.inReview == true:
            let raw = item.representedObject as? String
            return raw == FormatCommand.moveLineUp.rawValue || raw == FormatCommand.moveLineDown.rawValue
        case #selector(performFormatCommand(_:)), #selector(performTableOperation(_:)), #selector(insertTableOfSize(_:)):
            // Don't steal shortcuts from other text fields (find bar, chat composer).
            if let fr = window?.firstResponder as? NSTextView, fr !== currentEditor?.textView, fr.isFieldEditor || fr.window != nil, !(fr is MarkdownTextView) {
                return false
            }
            return editable
        case #selector(toggleInlineRendering(_:)):
            item.state = AppSettings.shared.inlineRendering ? .on : .off
            return true
        case #selector(togglePreview(_:)):
            item.state = workspace.mode == .preview ? .on : .off
            return hasDoc
        case #selector(toggleSideBySide(_:)):
            item.state = workspace.mode == .split ? .on : .off
            return hasDoc
        case #selector(toggleClaudePanel(_:)):
            item.state = workspace.chatVisible ? .on : .off
            return true
        case #selector(deleteCurrentSession(_:)):
            return !workspace.chat.isRunning
        case #selector(askClaudeAboutSelection(_:)):
            return editable && (currentEditor?.textView.selectedRange().length ?? 0) > 0
        case #selector(saveDocument(_:)), #selector(closeTab(_:)):
            return hasDoc
        case #selector(showFind(_:)), #selector(showReplace(_:)), #selector(findNext(_:)), #selector(findPrevious(_:)):
            return hasDoc
        case #selector(toggleSidebarSection(_:)):
            item.state = workspace.sidebarVisible ? .on : .off
            return true
        default:
            return true
        }
    }

    func validateToolbarItem(_ item: NSToolbarItem) -> Bool {
        if item.itemIdentifier == .approve, let bulk = bulkApproval {
            item.image = NSImage(systemSymbolName: bulk.approve ? "checkmark.seal" : "checkmark.seal.fill", accessibilityDescription: bulk.approve ? "Approve" : "Withdraw Approval")
            item.label = bulk.approve ? "Approve \(bulk.paths.count)" : "Approved"
            item.toolTip = bulk.approve ? "Approve the \(bulk.paths.count) selected items for implementation (⌥⌘A)." : "Withdraw approval for the \(bulk.paths.count) selected items (⌥⌘A)."
            return true
        }
        if item.itemIdentifier == .approve {
            let doc = workspace.selected
            let approved = doc?.info.approved == true
            item.image = NSImage(systemSymbolName: approved ? "checkmark.seal.fill" : "checkmark.seal", accessibilityDescription: approved ? "Withdraw Approval" : "Approve")
            item.label = approved ? "Approved" : "Approve"
            item.toolTip = approved ? "Approved for implementation. Click to withdraw approval (⌥⌘A)." : "Approve this item for implementation (⌥⌘A). Agents implement approved items only."
            return doc != nil && doc?.inReview != true && doc?.isPendingNewFile != true && doc?.info.itemType != nil
        }
        if item.itemIdentifier == .verify {
            let t = verificationTarget
            let verified = t.map { !$0.verify } ?? false
            let n = t?.paths.count ?? 1
            item.image = NSImage(systemSymbolName: verified ? "checkmark.shield.fill" : "checkmark.shield", accessibilityDescription: verified ? "Verified" : "Mark as Verified")
            item.label = verified ? "Verified" : (n > 1 ? "Verify \(n)" : "Verify")
            item.toolTip = t == nil ? "Mark a bug as verified (⌥⌘V). Open a bug to use it."
                : verified ? "Verified: the steps to reproduce no longer fail. Click to mark as fixed but not verified (⌥⌘V)."
                : n > 1 ? "Mark the \(n) selected bugs as verified (⌥⌘V)." : "Mark this bug as verified: the steps to reproduce no longer fail (⌥⌘V)."
            return t != nil
        }
        if item.itemIdentifier == .exportPDF { return workspace.selected != nil && workspace.selected?.isPendingNewFile != true }
        if item.itemIdentifier == .claude { return true }
        if item.itemIdentifier == .completeAI { return !workspace.chat.isRunning && QuickAction.complete.isAvailable(workspace) }
        if item.itemIdentifier.rawValue.hasPrefix("fmt.") || item.itemIdentifier == .heading || item.itemIdentifier == .alert { return workspace.selected != nil && workspace.selected?.inReview != true }
        return true
    }

    // MARK: Note actions

    @objc func saveDocument(_ sender: Any?) {
        workspace.selected?.save()
        updateTitle()
    }

    @objc func closeTab(_ sender: Any?) {
        if let doc = workspace.selected {
            workspace.close(doc)
        } else {
            window?.performClose(nil)
        }
    }

    @objc func newFeature(_ sender: Any?) { workspace.newItem(type: .feature) }
    @objc func newBug(_ sender: Any?) { workspace.newItem(type: .bug) }
    @objc func newTask(_ sender: Any?) { workspace.newItem(type: .task) }
    @objc func newDocument(_ sender: Any?) { workspace.newItem() }
    @objc func newPlannerFolder(_ sender: Any?) { workspace.newFolder() }
    @objc func rescanRepo(_ sender: Any?) { workspace.checkExternalChanges() }
    @objc func toggleOtherFolders(_ sender: Any?) { AppSettings.shared.showOtherFolders.toggle() }

    /// View › Items › All / Open / Done (`representedObject` is the filter's raw value).
    @objc func setItemFilter(_ sender: Any?) {
        guard let raw = (sender as? NSMenuItem)?.representedObject as? String, let f = ItemFilter(rawValue: raw) else { return }
        workspace.itemFilter = f
    }

    /// ⌥⌘D: hide done items, or show everything again.
    @objc func toggleFavoriteRepo(_ sender: Any?) {
        RepoLists.shared.toggleFavorite(workspace.rootURL.path)
    }

    @objc func toggleHideDone(_ sender: Any?) {
        workspace.itemFilter = workspace.itemFilter == .open ? .all : .open
    }

    @objc func assignMissingIDs(_ sender: Any?) {
        guard let f = workspace.selectedFolder else { return }
        workspace.assignMissingIDs(in: f)
    }

    @objc func updateAgentInstructions(_ sender: Any?) {
        guard let f = workspace.selectedFolder else { return }
        workspace.writeInstructions(f)
    }

    /// File › Export as PDF… (⇧⌘E) and the toolbar button: the selected item.
    @objc func exportPDF(_ sender: Any?) { Exporter.exportPDF(from: self) }

    /// With several items selected in the sidebar (FEAT-0016), ⌥⌘A and the toolbar button act on all of them:
    /// they approve every one if any is unapproved, otherwise they withdraw approval from all.
    var bulkApproval: (paths: [String], approve: Bool)? {
        guard workspace.selectedItemPaths.count > 1 else { return nil }
        let typed = workspace.items.filter { workspace.selectedItemPaths.contains($0.mdPath) && $0.itemType != nil }
        guard typed.count > 1 else { return nil }
        return (typed.map(\.mdPath), typed.contains { !itemIsApproved(item: $0) })
    }

    /// Item › Approve for Implementation / Withdraw Approval (⌥⌘A) and the toolbar button.
    @objc func toggleApproval(_ sender: Any?) {
        if let bulk = bulkApproval { workspace.setApproved(paths: bulk.paths, bulk.approve); return }
        guard let doc = workspace.selected, !doc.isPendingNewFile, doc.info.itemType != nil else { NSSound.beep(); return }
        workspace.setApproved(doc.path, doc.info.approved != true)
    }

    /// Bugs among the selected items (several selected) or the open bug: what ⌥⌘V and the Verify button act on.
    /// They mark every one verified if any isn't, otherwise they take verification back (FEAT-0024).
    var verificationTarget: (paths: [String], verify: Bool)? {
        if workspace.selectedItemPaths.count > 1 {
            let bugs = workspace.items.filter { workspace.selectedItemPaths.contains($0.mdPath) && $0.itemType == .bug }
            guard !bugs.isEmpty else { return nil }
            return (bugs.map(\.mdPath), bugs.contains { !$0.isVerifiedBug })
        }
        guard let doc = workspace.selected, !doc.isPendingNewFile, !doc.inReview, doc.info.itemType == .bug else { return nil }
        return ([doc.path], !doc.info.isVerifiedBug)
    }

    /// Item › Mark as Verified / Mark as Not Verified (⌥⌘V) and the toolbar button.
    @objc func toggleVerified(_ sender: Any?) {
        guard let t = verificationTarget else { NSSound.beep(); return }
        workspace.setVerified(paths: t.paths, t.verify)
    }

    @objc func attachFiles(_ sender: Any?) {
        guard let doc = workspace.selected else { return }
        workspace.pickAttachments(for: doc)
    }

    @objc func convertToItemFolder(_ sender: Any?) {
        guard let doc = workspace.selected else { return }
        workspace.convertToFolder(doc.path)
    }

    @objc func runQuickAction(_ sender: Any?) {
        let raw = (sender as? NSMenuItem)?.representedObject as? String ?? (sender as? NSToolbarItem).map { _ in QuickAction.complete.rawValue }
        guard let raw, let a = QuickAction(rawValue: raw) else { return }
        workspace.runQuickAction(a)
    }

    @objc func nextTab(_ sender: Any?) { workspace.selectNextTab(1) }
    @objc func previousTab(_ sender: Any?) { workspace.selectNextTab(-1) }

    @objc func toggleSidebarSection(_ sender: Any?) {
        workspace.sidebarVisible.toggle()
    }

    @objc func toggleClaudePanel(_ sender: Any?) {
        workspace.chatVisible.toggle()
    }

    /// Assistant › New Conversation: the next message starts over and picks the model again.
    @objc func deleteCurrentSession(_ sender: Any?) {
        workspace.chat.newConversation()
    }

    /// Files dropped on the editor area: Markdown files in this repo open; other files attach to the open item.
    func openDropped(_ urls: [URL]) {
        let inRepo = urls.filter { FileIndex.isMarkdown($0) && FileIndex.isInside($0, root: workspace.rootURL) }
        for u in inRepo { workspace.open(workspace.relativePath(u)) }
        let rest = urls.filter { !inRepo.contains($0) }
        guard !rest.isEmpty else { return }
        if let doc = workspace.selected, !doc.inReview, !doc.isPendingNewFile { workspace.addAttachments(rest, to: doc) } else { NSSound.beep() }
    }

    /// A short message in the status bar (or an alert when no item is open).
    func flash(_ message: String, isError: Bool = false) {
        if let ed = currentEditor { ed.status.show(message, seconds: isError ? 10 : 5) }
        else if isError { Prompt.error(message) }
    }

    // MARK: Links

    func openRelativeLink(_ href: String, from doc: Document?) {
        if href.hasPrefix("#") {
            preview.scrollToAnchor(String(href.dropFirst()))
            return
        }
        if let u = URL(string: href), let scheme = u.scheme, ["http", "https", "mailto"].contains(scheme.lowercased()) {
            NSWorkspace.shared.open(u)
            return
        }
        // A relative link to another file in the repo: Markdown opens in a tab, anything else in its app.
        let target = href.components(separatedBy: "#").first ?? href
        guard let doc, let url = doc.resolve(target), FileManager.default.fileExists(atPath: url.path) else { NSSound.beep(); return }
        if FileIndex.isMarkdown(url) { workspace.open(workspace.relativePath(url)) } else { NSWorkspace.shared.open(url) }
    }

    func jumpToHeading(_ heading: String) {
        guard let ed = currentEditor else { return }
        let target = WikiLinkResolver.slug(heading)
        let hs = MarkdownEditing.headings(in: ed.text)
        if let h = hs.first(where: { WikiLinkResolver.slug(MarkdownEditing.plainHeading($0.text)) == target || $0.text.caseInsensitiveCompare(heading) == .orderedSame }) {
            if workspace.mode.showsEditor { ed.scrollToLine(h.line, select: true) } else { preview.scrollToLine(h.line) }
        }
    }

    func jumpToOutline(_ heading: MarkdownEditing.Heading) {
        if !workspace.mode.showsEditor {
            preview.scrollToLine(heading.line)
        } else {
            currentEditor?.scrollToLine(heading.line, select: true)
            currentEditor?.focus()
        }
    }

    // MARK: Find

    @objc func showFind(_ sender: Any?) {
        if !workspace.mode.showsEditor { setMode(.source) }
        workspace.findShowsReplace = false
        workspace.showFindBar = true
        findBar.useSelectionIfAny()
        findBar.focusRequested += 1
    }

    @objc func showReplace(_ sender: Any?) {
        if !workspace.mode.showsEditor { setMode(.source) }
        workspace.findShowsReplace = true
        workspace.showFindBar = true
        findBar.useSelectionIfAny()
        findBar.focusRequested += 1
    }

    @objc func findNext(_ sender: Any?) { findBar.next() }
    @objc func findPrevious(_ sender: Any?) { findBar.previous() }


    // MARK: Claude

    /// Puts the selection in the assistant composer as a quote and shows the panel.
    @objc func askClaudeAboutSelection(_ sender: Any?) {
        guard let ed = currentEditor else { NSSound.beep(); return }
        let sel = ed.textView.selectedRange()
        guard sel.length > 0 else { NSSound.beep(); return }
        let quote = (ed.nsText.substring(with: sel)).split(separator: "\n", omittingEmptySubsequences: false).map { "> " + $0 }.joined(separator: "\n")
        workspace.chat.draft = quote + "\n\n"
        workspace.chatVisible = true
    }


    // MARK: Window delegate

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        workspace.prepareToClose()
    }

    func windowWillClose(_ notification: Notification) {
        AppDelegate.shared?.windowClosed(self)
    }

    func windowDidResignKey(_ notification: Notification) {
        workspace.saveAll()
    }

    // MARK: Toolbar

    /// The Claude button exists only when the CLI is installed.
    func updateClaudeToolbarItem() {
        guard let tb = window?.toolbar else { return }
        let index = tb.items.firstIndex { $0.itemIdentifier == .claude }
        let available = true
        if !available, let index { tb.removeItem(at: index) }
        if available, index == nil, !tb.customizationPaletteIsRunning { tb.insertItem(withItemIdentifier: .claude, at: tb.items.count) }
        // Verify (FEAT-0024) is added once to toolbars saved before it existed, next to Approve.
        let verifyKey = "toolbar.verifyAdded"
        if !UserDefaults.standard.bool(forKey: verifyKey), !tb.customizationPaletteIsRunning {
            if !tb.items.contains(where: { $0.itemIdentifier == .verify }) {
                let at = tb.items.firstIndex { $0.itemIdentifier == .approve }.map { $0 + 1 } ?? tb.items.count
                tb.insertItem(withItemIdentifier: .verify, at: at)
            }
            UserDefaults.standard.set(true, forKey: verifyKey)
        }
        // Complete with AI (FEAT-0015) is added once to toolbars saved before it existed; removing it later sticks.
        let addedKey = "toolbar.completeAIAdded"
        if available, !UserDefaults.standard.bool(forKey: addedKey), !tb.customizationPaletteIsRunning {
            if !tb.items.contains(where: { $0.itemIdentifier == .completeAI }) {
                let at = tb.items.firstIndex { $0.itemIdentifier == .claude } ?? tb.items.count
                tb.insertItem(withItemIdentifier: .completeAI, at: at)
            }
            UserDefaults.standard.set(true, forKey: addedKey)
        }
    }

    private func buildToolbar() {
        let tb = NSToolbar(identifier: "PlannerToolbar.v2")
        tb.delegate = self
        tb.allowsUserCustomization = true
        tb.autosavesConfiguration = true
        tb.displayMode = .iconOnly
        window?.toolbar = tb
        window?.toolbarStyle = .unified
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [.toggleSidebar, .sidebarTrackingSeparator, .newItem, .approve, .verify, .mode, .inlineRender, .exportPDF, .flexibleSpace, .heading, .fmtBold, .fmtItalic, .fmtStrike, .fmtCode, .fmtLink, .fmtImage,
         .space, .fmtBullet, .fmtNumbered, .fmtTask, .fmtQuote, .alert, .fmtCodeBlock, .fmtTable, .attach, .flexibleSpace, .completeAI, .claude]
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar) + [.space, .flexibleSpace, .inspectorTrackingSeparator]
    }

    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier, willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        switch id {
        case .mode:
            let control = NSSegmentedControl(labels: ["Source", "Split", "Preview"], trackingMode: .selectOne, target: self, action: #selector(modeSegmentChanged(_:)))
            control.selectedSegment = Self.modeSegments.firstIndex(of: workspace.mode) ?? 0
            control.toolTip = "Source, Side by Side or Preview (⌘/ toggles Preview, ⌃⌘/ Side by Side)"
            control.setToolTip("Source", forSegment: 0)
            control.setToolTip("Editor and preview side by side (⌃⌘/)", forSegment: 1)
            control.setToolTip("Preview (⌘/)", forSegment: 2)
            modeControl = control
            let item = NSToolbarItem(itemIdentifier: id)
            item.view = control
            item.label = "Mode"
            item.paletteLabel = "Source / Split / Preview"
            return item
        case .inlineRender:
            let button = NSButton(image: NSImage(systemSymbolName: "text.below.photo", accessibilityDescription: "Show Images and Diagrams Inline")!,
                                  target: self, action: #selector(toggleInlineRendering(_:)))
            button.setButtonType(.pushOnPushOff)
            button.bezelStyle = .toolbar
            inlineButton = button
            updateInlineButton()
            let item = NSToolbarItem(itemIdentifier: id)
            item.view = button
            item.label = "Inline"
            item.paletteLabel = "Show Images and Diagrams Inline"
            return item
        case .newItem:
            let item = NSMenuToolbarItem(itemIdentifier: id)
            let menu = NSMenu()
            for (title, sel) in [("New Feature…", #selector(newFeature(_:))), ("New Bug…", #selector(newBug(_:))), ("New Task…", #selector(newTask(_:))), ("New Planner Folder…", #selector(newPlannerFolder(_:)))] {
                let mi = NSMenuItem(title: title, action: sel, keyEquivalent: "")
                mi.target = self
                menu.addItem(mi)
            }
            item.menu = menu
            item.image = NSImage(systemSymbolName: "plus.square.on.square", accessibilityDescription: "New")
            item.label = "New"
            item.paletteLabel = "New Item"
            item.toolTip = "New feature, bug, task or planner folder"
            item.showsIndicator = true
            return item
        case .approve:
            let item = NSToolbarItem(itemIdentifier: id)
            item.image = NSImage(systemSymbolName: "checkmark.seal", accessibilityDescription: "Approve")
            item.label = "Approve"
            item.paletteLabel = "Approve for Implementation"
            item.target = self
            item.action = #selector(toggleApproval(_:))
            item.isBordered = true
            return item
        case .verify:
            let item = NSToolbarItem(itemIdentifier: id)
            item.image = NSImage(systemSymbolName: "checkmark.shield", accessibilityDescription: "Mark as Verified")
            item.label = "Verify"
            item.paletteLabel = "Mark as Verified"
            item.target = self
            item.action = #selector(toggleVerified(_:))
            item.isBordered = true
            return item
        case .exportPDF:
            let item = NSToolbarItem(itemIdentifier: id)
            item.image = NSImage(systemSymbolName: "arrow.down.document", accessibilityDescription: "Export as PDF")
                ?? NSImage(systemSymbolName: "doc.richtext", accessibilityDescription: "Export as PDF")
            item.label = "PDF"
            item.paletteLabel = "Export as PDF"
            item.toolTip = "Export this item as a PDF (⇧⌘E)"
            item.target = self
            item.action = #selector(exportPDF(_:))
            item.isBordered = true
            return item
        case .attach:
            let item = NSToolbarItem(itemIdentifier: id)
            item.image = NSImage(systemSymbolName: "paperclip", accessibilityDescription: "Attach Files")
            item.label = "Attach"
            item.paletteLabel = "Attach Files"
            item.toolTip = "Attach files to this item (⇧⌘A)"
            item.target = self
            item.action = #selector(attachFiles(_:))
            item.isBordered = true
            return item
        case .heading:
            let item = NSMenuToolbarItem(itemIdentifier: id)
            let menu = NSMenu()
            for cmd in [FormatCommand.paragraph, .heading1, .heading2, .heading3, .heading4, .heading5, .heading6] {
                let mi = NSMenuItem(title: cmd.title, action: #selector(headingMenuAction(_:)), keyEquivalent: "")
                mi.representedObject = cmd.rawValue
                mi.target = self
                menu.addItem(mi)
            }
            item.menu = menu
            item.image = NSImage(systemSymbolName: "textformat.size", accessibilityDescription: "Heading")
            item.label = "Heading"
            item.paletteLabel = "Heading"
            item.toolTip = "Heading"
            item.showsIndicator = true
            return item
        case .alert:
            let item = NSMenuToolbarItem(itemIdentifier: id)
            let menu = NSMenu()
            for cmd in FormatCommand.alerts {
                let mi = cmd.menuItem()
                mi.target = self
                menu.addItem(mi)
            }
            item.menu = menu
            item.image = NSImage(systemSymbolName: "exclamationmark.bubble", accessibilityDescription: "Alert")
            item.label = "Alert"
            item.paletteLabel = "Alert"
            item.toolTip = "Insert a GitHub alert (Note, Tip, Important, Warning, Caution)"
            item.showsIndicator = true
            return item
        case .fmtTable:
            let item = NSMenuToolbarItem(itemIdentifier: id)
            let menu = NSMenu()
            for (cols, rows) in [(2, 2), (3, 3), (4, 3), (4, 4)] {
                let mi = NSMenuItem(title: "\(cols) × \(rows) Table", action: #selector(insertTableOfSize(_:)), keyEquivalent: "")
                mi.representedObject = [cols, rows]
                mi.target = self
                menu.addItem(mi)
            }
            let other = FormatCommand.table.menuItem()
            other.title = "Other Size…"
            menu.addItem(other)
            menu.addItem(.separator())
            for cmd in [FormatCommand.convertToTable, .formatTable] { menu.addItem(cmd.menuItem()) }
            menu.items.forEach { if $0.target == nil && $0.action != nil { $0.target = self } }
            item.menu = menu
            item.image = NSImage(systemSymbolName: "tablecells", accessibilityDescription: "Table")
            item.label = "Table"
            item.paletteLabel = "Table"
            item.toolTip = "Insert or format a table"
            item.showsIndicator = true
            return item
        case .fmtImage:
            let item = NSMenuToolbarItem(itemIdentifier: id)
            let menu = NSMenu()
            for cmd in [FormatCommand.image, .imageLink] {
                let mi = cmd.menuItem()
                mi.target = self
                menu.addItem(mi)
            }
            item.menu = menu
            item.image = NSImage(systemSymbolName: "photo", accessibilityDescription: "Image")
            item.label = "Image"
            item.paletteLabel = "Image"
            item.toolTip = "Add an image file to the item's images folder, or insert a link to a web image"
            item.showsIndicator = true
            return item
        case .completeAI:
            let item = NSToolbarItem(itemIdentifier: id)
            item.image = NSImage(systemSymbolName: "wand.and.stars", accessibilityDescription: "Complete with AI")
            item.label = "Complete"
            item.paletteLabel = "Complete with AI"
            item.toolTip = QuickAction.complete.help
            item.target = self
            item.action = #selector(runQuickAction(_:))
            item.isBordered = true
            return item
        case .claude:
            let item = NSToolbarItem(itemIdentifier: id)
            item.image = NSImage(systemSymbolName: "sparkles", accessibilityDescription: "Assistant")
            item.label = "Assistant"
            item.paletteLabel = "Assistant Panel"
            item.toolTip = "Toggle the assistant panel (⇧⌘L)"
            item.target = self
            item.action = #selector(toggleClaudePanel(_:))
            item.isBordered = true
            return item
        default:
            guard id.rawValue.hasPrefix("fmt."), let cmd = FormatCommand(rawValue: String(id.rawValue.dropFirst(4))) else { return nil }
            let item = NSToolbarItem(itemIdentifier: id)
            item.image = NSImage(systemSymbolName: cmd.symbol, accessibilityDescription: cmd.title)
            item.label = cmd.title.replacingOccurrences(of: "…", with: "")
            item.paletteLabel = item.label
            item.toolTip = cmd.title.replacingOccurrences(of: "…", with: "")
            item.target = self
            item.action = #selector(performFormatCommand(_:))
            item.isBordered = true
            return item
        }
    }
}

extension NSToolbarItem.Identifier {
    static let mode = Self("mode")
    static let inlineRender = Self("inlineRender")
    static let newItem = Self("newItem")
    static let approve = Self("approve")
    static let verify = Self("verify")
    static let exportPDF = Self("exportPDF")
    static let attach = Self("attach")
    static let heading = Self("heading")
    static let alert = Self("alert")
    static let claude = Self("claude")
    static let completeAI = Self("completeAI")
    static let fmtBold = Self("fmt.bold")
    static let fmtItalic = Self("fmt.italic")
    static let fmtStrike = Self("fmt.strikethrough")
    static let fmtCode = Self("fmt.inlineCode")
    static let fmtLink = Self("fmt.link")
    static let fmtImage = Self("fmt.image")
    static let fmtBullet = Self("fmt.bulletList")
    static let fmtNumbered = Self("fmt.numberedList")
    static let fmtTask = Self("fmt.taskList")
    static let fmtQuote = Self("fmt.blockquote")
    static let fmtCodeBlock = Self("fmt.codeBlock")
    static let fmtTable = Self("fmt.table")
    static let fmtRule = Self("fmt.horizontalRule")
}

extension String {
    var abbreviatingWithTildeInPath: String { (self as NSString).abbreviatingWithTildeInPath }
}

/// Hosts the current document's editor, the shared preview web view, or both side by side (Split).
final class EditorContainerView: NSView, NSSplitViewDelegate {
    weak var preview: NSView?
    private weak var current: NSView?
    private var restoreSplit = false
    private static let splitKey = "editorPreviewSplitFraction"

    private lazy var split: NSSplitView = {
        let s = NSSplitView()
        s.isVertical = true
        s.dividerStyle = .thin
        s.delegate = self
        return s
    }()

    /// `reattach` re-adds the view even if it is already shown: TextKit 2 doesn't redraw text that was
    /// replaced while the editor was hidden (as during a review) until the view is attached again.
    func show(editor: EditorController?, mode: EditorMode, reattach: Bool = false) {
        let editorView = editor?.scrollView
        let target: NSView?
        switch mode {
        case .source: target = editorView
        case .preview: target = preview
        case .split: target = editorView == nil ? nil : split
        }
        if mode == .split, let editorView, let preview {
            let panes = split.subviews
            if reattach || panes.count != 2 || panes[0] !== editorView || panes[1] !== preview {
                panes.forEach { $0.removeFromSuperview() }
                editorView.removeFromSuperview()
                preview.removeFromSuperview()
                editorView.autoresizingMask = [.width, .height]
                preview.autoresizingMask = [.width, .height]
                split.addSubview(editorView)
                split.addSubview(preview)
                split.adjustSubviews()
                restoreSplit = true
            }
        }
        if reattach || target !== current || target?.superview !== self {
            // Coming from Source or Preview into Split, the old view has just been moved into `split`;
            // only take it out if it is still shown directly in the container.
            if let old = current, old.superview === self { old.removeFromSuperview() }
            if let target {
                target.removeFromSuperview()
                target.frame = bounds
                target.autoresizingMask = [.width, .height]
                addSubview(target)
            }
            current = target
        }
        if mode == .split { applySavedSplit() }
        if let ed = editor, mode.showsEditor {
            DispatchQueue.main.async { ed.fitToContainer(); ed.highlightVisible() }
        }
    }

    /// Puts the divider where it was last left (half way the first time).
    private func applySavedSplit() {
        guard restoreSplit, split.subviews.count == 2, split.bounds.width > 0 else { return }
        restoreSplit = false
        let saved = UserDefaults.standard.double(forKey: Self.splitKey)
        let fraction = saved > 0.1 && saved < 0.9 ? saved : 0.5
        split.setPosition((split.bounds.width - split.dividerThickness) * fraction, ofDividerAt: 0)
    }

    override func resizeSubviews(withOldSize oldSize: NSSize) {
        super.resizeSubviews(withOldSize: oldSize)
        current?.frame = bounds
        if current === split { applySavedSplit() }
    }

    // MARK: Split view delegate

    func splitView(_ splitView: NSSplitView, constrainMinCoordinate proposedMinimumPosition: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat {
        max(proposedMinimumPosition, 200)
    }

    func splitView(_ splitView: NSSplitView, constrainMaxCoordinate proposedMaximumPosition: CGFloat, ofSubviewAt dividerIndex: Int) -> CGFloat {
        min(proposedMaximumPosition, splitView.bounds.width - 200)
    }

    func splitView(_ splitView: NSSplitView, canCollapseSubview subview: NSView) -> Bool { false }

    /// The editor keeps its share of the width when the window is resized.
    func splitView(_ splitView: NSSplitView, shouldAdjustSizeOfSubview view: NSView) -> Bool { true }

    func splitViewDidResizeSubviews(_ notification: Notification) {
        guard !restoreSplit, split.subviews.count == 2, split.bounds.width > 0, split.window != nil,
              let ed = split.subviews.first else { return }
        // Only a drag of the divider changes the saved position (a resize keeps proportions).
        if (notification.userInfo?["NSSplitViewDividerIndex"] as? Int) == 0 {
            UserDefaults.standard.set(Double(ed.frame.width / max(split.bounds.width - split.dividerThickness, 1)), forKey: Self.splitKey)
        }
    }
}
