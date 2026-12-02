// SPDX-License-Identifier: Apache-2.0
import AppKit
import Combine
import SwiftUI
import MarkdownCore

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    static private(set) var shared: AppDelegate?
    /// One window per open repo.
    private(set) var controllers: [WorkspaceWindowController] = []
    private var settingsWindow: NSWindow?
    private var finishedLaunching = false
    private var pendingOpens: [URL] = []
    private var terminating = false
    private var sessionSaveWork: DispatchWorkItem?
    private var restoring = false

    override init() {
        super.init()
        AppDelegate.shared = self
    }

    var activeController: WorkspaceWindowController? {
        controllers.first { $0.window?.isKeyWindow == true } ?? controllers.first { $0.window?.isMainWindow == true } ?? controllers.last
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = MainMenu.build(delegate: self)
        // Don't use AppKit's restoration; we restore our own session.
        UserDefaults.standard.set(false, forKey: "NSQuitAlwaysKeepsWindows")
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        finishedLaunching = true
        // `Planner /path/to/repo` or `open -a Planner /path/to/repo` opens that repo.
        if LaunchFlags.uiTest {
            // UI tests open exactly the fixture repo, with no session restore.
            if let r = LaunchFlags.repo { pendingOpens.append(URL(fileURLWithPath: r, isDirectory: true)) }
        } else {
            let args = ProcessInfo.processInfo.arguments.dropFirst().filter { !$0.hasPrefix("-") && $0 != "YES" && $0 != "NO" }
            for a in args { pendingOpens.append(URL(fileURLWithPath: a, isDirectory: true)) }
        }
        if !pendingOpens.isEmpty {
            for u in pendingOpens { openRepo(u) }
            pendingOpens = []
        } else if AppSettings.shared.restoreSession && !LaunchFlags.uiTest {
            restoreSession()
        }
        if controllers.isEmpty && !LaunchFlags.uiTest { openRepoPanel(nil) }
        if Screenshot.path != nil, let wc = controllers.first { Screenshot.run(wc) }
    }

    func applicationWillResignActive(_ notification: Notification) {
        for c in controllers { c.workspace.saveAll() }
        saveSession()
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        if finishedLaunching { for c in controllers { c.workspace.checkExternalChanges() } }
    }

    /// Debounced session save, so a crash or force-quit still restores recent state.
    func scheduleSessionSave() {
        guard finishedLaunching, !restoring else { return }
        sessionSaveWork?.cancel()
        let work = DispatchWorkItem { [weak self] in self?.saveSession() }
        sessionSaveWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.0, execute: work)
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        saveSession()
        for c in controllers where !c.workspace.prepareToClose() { return .terminateCancel }
        terminating = true
        return .terminateNow
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag {
            if let c = controllers.first { c.showWindow(nil) } else { openRepoPanel(nil) }
        }
        return true
    }

    /// Folders dropped on the Dock icon (or opened with `open -a Planner`) open as repos.
    func application(_ application: NSApplication, open urls: [URL]) {
        guard finishedLaunching else { pendingOpens += urls; return }
        for u in urls { openRepo(u) }
    }

    // MARK: Repos and windows

    /// Opens a repo folder in its own window (or brings its window forward). A folder inside a git repo opens the repo.
    @discardableResult
    func openRepo(_ url: URL, session: WindowSession? = nil) -> WorkspaceWindowController? {
        var isDir: ObjCBool = false
        guard let canonical = repoRoot(for: url, isDir: &isDir) else { return nil }
        if let existing = controllers.first(where: { RepoLists.normalize($0.workspace.rootURL.path) == RepoLists.normalize(canonical.path) }) {
            existing.showWindow(nil)
            if !isDir.boolValue, FileIndex.isMarkdown(url) { existing.workspace.open(existing.workspace.relativePath(url)) }
            return existing
        }
        let ws: Workspace
        do { ws = try Workspace(root: canonical) } catch {
            Prompt.error("Couldn't open \(canonical.path): \(errorMessage(error))")
            return nil
        }
        let wc = WorkspaceWindowController(workspace: ws)
        controllers.append(wc)
        if let session { restore(session, into: wc) }
        if !isDir.boolValue, FileIndex.isMarkdown(url) { ws.open(ws.relativePath(url)) }
        wc.showWindow(nil)
        RecentRepos.add(canonical.path)
        scheduleSessionSave()
        return wc
    }

    /// The canonical repo root for a folder or file (a folder inside a git repo gives the repo), or nil if it's gone.
    private func repoRoot(for url: URL, isDir: inout ObjCBool) -> URL? {
        guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir) else { return nil }
        var root = isDir.boolValue ? url : url.deletingLastPathComponent()
        if let r = findRepoRoot(path: root.path) { root = URL(fileURLWithPath: r, isDirectory: true) }
        return URL(fileURLWithPath: FileIndex.canonicalPath(root), isDirectory: true)
    }

    /// Opens a repo the user picked (Open Repo…, Open Recent, Open Favorite, the Favorites and Recents tabs). With
    /// "Open repos in the current window" on (the default) the current window switches to it (FEAT-0017); otherwise
    /// it gets a new window. Holding ⌥, or `newWindow`, does the opposite of the setting. A repo that is already open
    /// in a window just comes forward.
    @discardableResult
    func openRepoFromUser(_ url: URL, newWindow: Bool? = nil, optionHeld: Bool = NSEvent.modifierFlags.contains(.option)) -> WorkspaceWindowController? {
        let sameWindow = newWindow.map { !$0 } ?? (AppSettings.shared.openReposInSameWindow != optionHeld)
        guard sameWindow, let current = activeController else { return openRepo(url) }
        return switchRepo(current, to: url)
    }

    /// Replaces the repo shown in `wc` with the one at `url` (FEAT-0017). The window keeps its place and size; the
    /// repo it leaves remembers its open items, folder and panels for the next time it is opened.
    @discardableResult
    func switchRepo(_ wc: WorkspaceWindowController, to url: URL) -> WorkspaceWindowController? {
        var isDir: ObjCBool = false
        guard let canonical = repoRoot(for: url, isDir: &isDir) else {
            Prompt.error("“\(url.path.abbreviatingWithTildeInPath)” no longer exists.")
            return nil
        }
        // Already open here or in another window: bring it forward (and open the file, if one was given).
        if controllers.contains(where: { RepoLists.normalize($0.workspace.rootURL.path) == RepoLists.normalize(canonical.path) }) { return openRepo(url) }
        let ws = wc.workspace
        if ws.chat.isRunning, !Prompt.confirm("The assistant is still working in \(ws.repoName).",
                                                message: "Switching this window to \(canonical.lastPathComponent) stops it. To keep it running, hold ⌥ to open the repo in a new window.",
                                                ok: "Stop and Switch") { return nil }
        guard ws.prepareToClose() else { return nil }
        RepoStateStore.save(ws.sessionState(frame: nil))
        var session = RepoStateStore.load(canonical.path)
            ?? WindowSession(root: canonical.path, tabs: [], selectedIndex: 0, selectedFolder: nil,
                             sidebarVisible: ws.sidebarVisible, chatVisible: false, mode: nil, frame: nil)
        let fullScreen = wc.window?.styleMask.contains(.fullScreen) == true
        if !fullScreen { session.frame = wc.window.map { NSStringFromRect($0.frame) } }
        guard let next = openRepo(url, session: session) else { return nil }
        wc.window?.orderOut(nil)
        wc.close()
        next.window?.makeKeyAndOrderFront(nil)
        if fullScreen { next.window?.toggleFullScreen(nil) }
        return next
    }

    /// File › Open Repo… (⌘O); File › Open Repo in New Window… (⌥⌘O) has tag 1.
    @objc func openRepoPanel(_ sender: Any?) {
        let newWindow: Bool? = (sender as? NSMenuItem)?.tag == 1 ? true : nil
        let optionHeld = NSEvent.modifierFlags.contains(.option)
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.message = "Choose a repo. Planner Explorer finds its planner folders (bugs, features, plans, issues…) by convention."
        panel.prompt = "Open Repo"
        if panel.runModal() == .OK, let url = panel.url { openRepoFromUser(url, newWindow: newWindow, optionHeld: optionHeld) }
    }

    @objc func openRecentRepo(_ sender: NSMenuItem) {
        guard let path = sender.representedObject as? String else { return }
        guard FileManager.default.fileExists(atPath: path) else {
            Prompt.error("“\((path as NSString).abbreviatingWithTildeInPath)” no longer exists. Remove it from the sidebar's Favorites or Recents tab.")
            return
        }
        openRepoFromUser(URL(fileURLWithPath: path, isDirectory: true), newWindow: sender.tag == 1 ? true : nil)
    }

    func windowClosed(_ wc: WorkspaceWindowController) {
        // Remember the repo's open items, so switching to it later (FEAT-0017) picks up where it was.
        if !terminating { RepoStateStore.save(wc.workspace.sessionState(frame: nil)) }
        if !terminating { saveSession() }
        wc.workspace.stopWatching()
        controllers.removeAll { $0 === wc }
        if !terminating { saveSession() }
    }

    // MARK: Menu actions

    @objc func showSettings(_ sender: Any?) {
        showSettings(tab: nil)
    }

    /// Opens Settings, on `tab` when given (the assistant's key errors open the AI tab).
    func showSettings(tab: SettingsNavigator.Tab?) {
        if let tab { SettingsNavigator.shared.tab = tab }
        if settingsWindow == nil {
            let w = NSWindow(contentViewController: NSHostingController(rootView: SettingsView()))
            w.title = "Settings"
            w.styleMask = [.titled, .closable]
            w.isReleasedWhenClosed = false
            settingsWindow = w
        }
        settingsWindow?.center()
        settingsWindow?.makeKeyAndOrderFront(nil)
    }

    @objc func showAbout(_ sender: Any?) {
        NSApp.orderFrontStandardAboutPanel(options: [
            .applicationName: "Planner Explorer",
            .credits: NSAttributedString(string: "A spec, plus feature specs, bug reports and tasks in your git repo, made ready for machine execution with an AI assistant on OpenRouter.\nCore \(coreVersion()) · Apache License 2.0 · About › Acknowledgements lists third-party licenses.",
                                         attributes: [.font: NSFont.systemFont(ofSize: 11), .foregroundColor: NSColor.secondaryLabelColor]),
            NSApplication.AboutPanelOptionKey(rawValue: "Copyright"): "Copyright 2026 Syncfusion, Inc.",
        ])
    }

    private var acknowledgementsWindow: NSWindow?

    /// About › Acknowledgements: THIRD_PARTY_LICENSES.md, bundled with the app.
    @objc func showAcknowledgements(_ sender: Any?) {
        if acknowledgementsWindow == nil {
            let text = Bundle.main.url(forResource: "THIRD_PARTY_LICENSES", withExtension: "md")
                .flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? "THIRD_PARTY_LICENSES.md is missing from the app bundle."
            let scroll = NSTextView.scrollableTextView()
            let tv = scroll.documentView as! NSTextView
            tv.isEditable = false
            tv.font = .monospacedSystemFont(ofSize: 11, weight: .regular)
            tv.string = text
            tv.textContainerInset = NSSize(width: 12, height: 12)
            let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 760, height: 620), styleMask: [.titled, .closable, .resizable, .miniaturizable], backing: .buffered, defer: false)
            w.title = "Acknowledgements"
            w.contentView = scroll
            w.isReleasedWhenClosed = false
            w.center()
            acknowledgementsWindow = w
        }
        acknowledgementsWindow?.makeKeyAndOrderFront(nil)
    }

    // MARK: Session

    func saveSession() {
        guard finishedLaunching, !restoring else { return }
        SessionStore.save(controllers.map { $0.workspace.sessionState(frame: $0.window.map { NSStringFromRect($0.frame) }) })
    }

    func restoreSession() {
        restoring = true
        defer { restoring = false }
        for s in SessionStore.load() {
            openRepo(URL(fileURLWithPath: s.root, isDirectory: true), session: s)
        }
    }

    private func restore(_ s: WindowSession, into wc: WorkspaceWindowController) {
        let ws = wc.workspace
        if let f = s.frame { wc.window?.setFrame(NSRectFromString(f), display: true) }
        // Paths saved before `plans` moved to `.plans` (FEAT-0019) are looked up at their new place.
        let resolve: (String) -> String? = { p in FileManager.default.fileExists(atPath: ws.url(for: p).path) ? p : ws.migratedPath(p) }
        if let folder = s.selectedFolder.flatMap(resolve), ws.folder(folder) != nil { ws.selectedFolder = folder }
        for path in s.tabs.compactMap(resolve) { ws.open(path, select: false) }
        if !ws.tabs.isEmpty { ws.selectedID = ws.tabs[min(max(0, s.selectedIndex), ws.tabs.count - 1)].id }
        ws.sidebarVisible = s.sidebarVisible
        if s.chatVisible { ws.chatVisible = true }
    }
}
