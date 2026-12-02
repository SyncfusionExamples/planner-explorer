// SPDX-License-Identifier: Apache-2.0
import SwiftUI
import AppKit
import MarkdownCore

/// Left sidebar: the repo's folders (planner folders with their own icons, other folders greyed out or hidden),
/// then the items of the selected planner folder.
struct SidebarView: View {
    @ObservedObject var workspace: Workspace
    @ObservedObject var settings = AppSettings.shared
    @State private var headerTargeted = false

    var body: some View {
        VStack(spacing: 0) {
            header
            if workspace.showsSetupBanner { SetupBanner(workspace: workspace) }
            if workspace.showsPlansMigrationBanner { PlansMigrationBanner(workspace: workspace) }
            if !workspace.duplicates.isEmpty { duplicatesBanner }
            VSplitView {
                VStack(spacing: 0) {
                    SidebarTabPicker(selection: $settings.sidebarTab)
                    switch settings.sidebarTab {
                    case .folders: FolderListView(workspace: workspace)
                    case .favorites: RepoListView(workspace: workspace, kind: .favorites)
                    case .recents: RepoListView(workspace: workspace, kind: .recents)
                    }
                }
                .frame(minHeight: 120, idealHeight: 220)
                ItemListView(workspace: workspace)
                    .frame(minHeight: 160)
            }
        }
    }

    var header: some View {
        HStack(spacing: 6) {
            Image(systemName: "shippingbox").foregroundStyle(.secondary)
            Text(workspace.repoName).font(.headline).lineLimit(1)
                .help(workspace.rootURL.path + "\nDrop a folder here to move it to the top of the repo.")
                .dropDestination(for: String.self) { payloads, _ in
                    SidebarDrag.drop(payloads, onto: nil, workspace: workspace)
                } isTargeted: { headerTargeted = $0 }
                .padding(.horizontal, 3)
                .background(headerTargeted ? Color.accentColor.opacity(0.25) : .clear, in: RoundedRectangle(cornerRadius: 4))
            if !workspace.repo.isGitRepo() {
                Image(systemName: "exclamationmark.triangle").foregroundStyle(.orange)
                    .help("This folder isn't a git repository. Planner Explorer works, but nothing is versioned.")
            }
            Spacer()
            FavoriteButton(path: workspace.rootURL.path)
            Button { settings.showOtherFolders.toggle() } label: {
                Image(systemName: settings.showOtherFolders ? "eye" : "eye.slash")
            }
            .buttonStyle(.borderless)
            .help(settings.showOtherFolders ? "Hide Other Folders" : "Show Other Folders")
            Button { workspace.checkExternalChanges() } label: { Image(systemName: "arrow.clockwise") }
                .buttonStyle(.borderless).help("Rescan the Repo")
            Menu {
                Button("New Planner Folder…") { workspace.newFolder() }
                Button("New spec.md") { workspace.newSpec() }
                    .disabled(workspace.rootSpec != nil)
                if workspace.setupNeedsSpec || workspace.setupNeedsPlans {
                    Button("Set Up Repo (spec.md and plans)") { workspace.initialize() }
                }
                Divider()
                Button("New Feature…") { workspace.newItem(type: .feature) }
                Button("New Bug…") { workspace.newItem(type: .bug) }
                Button("New Task…") { workspace.newItem(type: .task) }
            } label: { Image(systemName: "plus") }
                .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
                .help("New")
        }
        .padding(.horizontal, 10).padding(.vertical, 8)
    }

    var duplicatesBanner: some View {
        HStack(spacing: 6) {
            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
            Text("\(workspace.duplicates.count) duplicate id\(workspace.duplicates.count == 1 ? "" : "s")")
                .font(.caption)
                .help(workspace.duplicates.map { "\($0.id): " + $0.mdPaths.joined(separator: ", ") }.joined(separator: "\n"))
            Spacer()
            Button("New ID for Newer") { workspace.fixDuplicates() }
                .controlSize(.small)
                .help("Give the newer item of each pair the next free id (and rename its folder)")
        }
        .padding(.horizontal, 10).padding(.vertical, 5)
        .background(Color.orange.opacity(0.12))
    }
}

// MARK: Tabs, favorites and recents (FEAT-0014)

/// Folders | Favorites | Recents, above the folder pane.
struct SidebarTabPicker: View {
    @Binding var selection: AppSettings.SidebarTab
    var body: some View {
        Picker("Sidebar", selection: $selection) {
            ForEach(AppSettings.SidebarTab.allCases) { t in
                Text(t.title).tag(t).help("Show \(t.title.lowercased())")
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .controlSize(.small)
        .padding(.horizontal, 10).padding(.top, 2).padding(.bottom, 4)
    }
}

/// A star that adds a repo to Favorites or removes it.
struct FavoriteButton: View {
    let path: String
    @ObservedObject var lists = RepoLists.shared
    var body: some View {
        let fav = lists.isFavorite(path)
        Button { lists.toggleFavorite(path) } label: {
            Image(systemName: fav ? "star.fill" : "star").foregroundStyle(fav ? Color.yellow : Color.secondary)
        }
        .buttonStyle(.borderless)
        .help(fav ? "Remove from Favorites (⌘D)" : "Add to Favorites (⌘D)")
        .accessibilityLabel(fav ? "Remove from Favorites" : "Add to Favorites")
    }
}

/// The Favorites or Recents tab: repos that open (or come forward) with one click.
struct RepoListView: View {
    enum Kind { case favorites, recents }
    @ObservedObject var workspace: Workspace
    let kind: Kind
    @ObservedObject var lists = RepoLists.shared

    private var paths: [String] { kind == .favorites ? lists.favorites : lists.recents }

    var body: some View {
        List {
            Section(kind == .favorites ? "Favorite Repos" : "Recent Repos") {
                if kind == .favorites {
                    ForEach(paths, id: \.self) { p in row(p) }
                        .onMove { lists.moveFavorites(from: $0, to: $1) }
                } else {
                    ForEach(paths, id: \.self) { p in row(p) }
                }
            }
        }
        .listStyle(.sidebar)
        .overlay {
            if paths.isEmpty {
                VStack(spacing: 8) {
                    Text(kind == .favorites ? "No favorite repos" : "No recent repos").foregroundStyle(.secondary)
                    if kind == .favorites {
                        Button("Add “\(workspace.repoName)” to Favorites") { lists.addFavorite(workspace.rootURL.path) }
                    }
                }
                .padding()
            }
        }
    }

    func row(_ p: String) -> some View {
        RepoRow(path: p, isCurrent: p == RepoLists.normalize(workspace.rootURL.path), isFavorite: lists.isFavorite(p))
            .contextMenu { menu(for: p) }
    }

    @ViewBuilder func menu(for p: String) -> some View {
        let exists = FileManager.default.fileExists(atPath: p)
        Button("Open") { RepoRow.open(p, newWindow: false) }.disabled(!exists)
        Button("Open in New Window") { RepoRow.open(p, newWindow: true) }.disabled(!exists)
        Button(lists.isFavorite(p) ? "Remove from Favorites" : "Add to Favorites") { lists.toggleFavorite(p) }
        if kind == .recents {
            Button("Remove from Recents") { lists.removeRecent(p) }
        }
        Divider()
        Button("Reveal in Finder") { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: p)]) }.disabled(!exists)
        Button("Copy Path") {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(p, forType: .string)
        }
        if kind == .recents {
            Divider()
            Button("Clear Recents") { lists.clearRecents() }
        }
    }
}

struct RepoRow: View {
    let path: String
    let isCurrent: Bool
    let isFavorite: Bool
    @State private var hovering = false

    var exists: Bool { FileManager.default.fileExists(atPath: path) }

    /// Switches this window to the repo, or opens it in a new window (setting, ⌥, or `newWindow`; FEAT-0017).
    static func open(_ path: String, newWindow: Bool? = nil) {
        let optionHeld = NSEvent.modifierFlags.contains(.option)
        // The switch closes the window this row lives in, so let the click finish first.
        DispatchQueue.main.async {
            AppDelegate.shared?.openRepoFromUser(URL(fileURLWithPath: path, isDirectory: true), newWindow: newWindow, optionHeld: optionHeld)
        }
    }

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: exists ? "shippingbox" : "exclamationmark.triangle")
                .foregroundStyle(exists ? Color.secondary : Color.orange)
            VStack(alignment: .leading, spacing: 1) {
                Text((path as NSString).lastPathComponent)
                    .fontWeight(isCurrent ? .semibold : .regular)
                    .lineLimit(1)
                Text((path as NSString).abbreviatingWithTildeInPath)
                    .font(.caption).foregroundStyle(.secondary)
                    .lineLimit(1).truncationMode(.middle)
            }
            Spacer(minLength: 4)
            if isCurrent {
                Image(systemName: "checkmark").font(.caption).foregroundStyle(.secondary).help("This window's repo")
            }
            if isFavorite || hovering {
                Button { RepoLists.shared.toggleFavorite(path) } label: {
                    Image(systemName: isFavorite ? "star.fill" : "star").foregroundStyle(isFavorite ? Color.yellow : Color.secondary)
                }
                .buttonStyle(.borderless)
                .help(isFavorite ? "Remove from Favorites" : "Add to Favorites")
            }
        }
        .opacity(exists ? 1 : 0.55)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .onTapGesture { if exists { RepoRow.open(path) } else { NSSound.beep() } }
        .help(exists ? path + (AppSettings.shared.openReposInSameWindow ? "\nClick to open it in this window; ⌥-click for a new window." : "\nClick to open it in a new window; ⌥-click to open it in this window.") : path + "\nThis folder no longer exists.")
    }
}

// MARK: Specs (FEAT-0018)

/// A spec.md in the sidebar: click to open it.
struct SpecRow: View {
    @ObservedObject var workspace: Workspace
    let spec: SpecFile

    var isOpen: Bool { workspace.selected?.path == spec.mdPath }
    var canAddPlans: Bool { !spec.dir.isEmpty && !spec.hasPlannerFolder }

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: SpecStyle.symbol)
                .foregroundStyle(Color(nsColor: SpecStyle.color))
                .frame(width: 16)
            VStack(alignment: .leading, spacing: 1) {
                Text(spec.title).lineLimit(1).fontWeight(isOpen ? .semibold : .regular)
                    .accessibilityIdentifier("spec:\(spec.mdPath)")
                Text(spec.mdPath).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            Spacer(minLength: 4)
            if canAddPlans {
                Button { workspace.initialize(spec.dir) } label: {
                    Image(systemName: "folder.badge.plus").foregroundStyle(.orange)
                }
                .buttonStyle(.borderless)
                .help("“\(spec.dir)” has no planner folder. Click to create \(spec.dir)/.plans with features and bugs folders.")
                .accessibilityLabel("Create a plans folder for \(spec.dir)")
            }
        }
        .contentShape(Rectangle())
        .onTapGesture { workspace.open(spec.mdPath) }
        .help(spec.dir.isEmpty ? "The repo's spec: what is being built. Click to open." : "The spec of “\(spec.dir)”. Click to open.")
        .contextMenu {
            Button("Open") { workspace.open(spec.mdPath) }
            Button("Complete with AI") { workspace.completeWithAI(spec.mdPath) }
                .disabled(workspace.chat.isRunning)
            if !spec.hasPlannerFolder {
                Button(spec.dir.isEmpty ? "Create Plans Folder" : "Create Plans Folder in “\(spec.dir)”") { workspace.initialize(spec.dir.isEmpty ? nil : spec.dir) }
            }
            Divider()
            Button("Export as PDF…") { if let wc = workspace.windowController { Exporter.exportPDF(spec.mdPath, from: wc) } }
            Button("Reveal in Finder") { NSWorkspace.shared.activateFileViewerSelecting([workspace.url(for: spec.mdPath)]) }
            Button("Copy Path") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(spec.mdPath, forType: .string)
            }
        }
    }
}

/// Offers one-click setup when the repo has no spec.md or no planner folder (FEAT-0018).
struct SetupBanner: View {
    @ObservedObject var workspace: Workspace

    var message: String {
        switch (workspace.setupNeedsSpec, workspace.setupNeedsPlans) {
        case (true, true): return "No spec.md or planner folder yet."
        case (true, false): return "No spec.md yet."
        default: return "No planner folder yet."
        }
    }

    var help: String {
        var parts: [String] = []
        if workspace.setupNeedsSpec { parts.append("spec.md at the top of the repo (what you are building)") }
        if workspace.setupNeedsPlans { parts.append(".plans/ with features and bugs folders and agent instructions") }
        return "Creates " + parts.joined(separator: " and ") + "."
    }

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: SpecStyle.symbol).foregroundStyle(Color(nsColor: SpecStyle.color))
            Text(message).font(.caption).lineLimit(2)
            Spacer(minLength: 4)
            Button(workspace.setupNeedsSpec && !workspace.setupNeedsPlans ? "Add spec.md" : "Set Up") { workspace.initialize() }
                .controlSize(.small)
                .fixedSize()
                .help(help)
            Button { workspace.dismissSetupBanner() } label: { Image(systemName: "xmark") }
                .buttonStyle(.borderless)
                .font(.caption)
                .help("Hide for this repo. The + menu can still set it up.")
                .accessibilityLabel("Hide")
        }
        .padding(.horizontal, 10).padding(.vertical, 5)
        .background(Color(nsColor: SpecStyle.color).opacity(0.12))
    }
}

/// Offers to move the repo's `plans` folder to `.plans` (FEAT-0019).
struct PlansMigrationBanner: View {
    @ObservedObject var workspace: Workspace

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "folder.badge.gearshape").foregroundStyle(.secondary)
            Text("Move plans/ to .plans?").font(.caption).lineLimit(2)
            Spacer(minLength: 4)
            Button("Move") { workspace.migratePlans() }
                .controlSize(.small)
                .fixedSize()
                .help("Renames plans/ to .plans/. Open items follow. Commit the rename afterwards.")
            Button { workspace.dismissPlansMigrationBanner() } label: { Image(systemName: "xmark") }
                .buttonStyle(.borderless)
                .font(.caption)
                .help("Hide for this repo. Right-click the plans folder to move it later.")
                .accessibilityLabel("Hide")
        }
        .padding(.horizontal, 10).padding(.vertical, 5)
        .background(Color.accentColor.opacity(0.10))
    }
}

// MARK: Folders

struct FolderListView: View {
    @ObservedObject var workspace: Workspace

    var body: some View {
        List(selection: Binding(get: { workspace.selectedFolder }, set: { workspace.selectedFolder = $0 })) {
            if !workspace.specs.isEmpty {
                Section(workspace.specs.count == 1 ? "Spec" : "Specs") {
                    ForEach(workspace.specs, id: \.mdPath) { spec in
                        SpecRow(workspace: workspace, spec: spec)
                    }
                }
            }
            Section("Folders") {
                ForEach(workspace.visibleFolders, id: \.relPath) { f in
                    FolderDropRow(workspace: workspace, folder: f)
                        .tag(f.relPath as String?)
                        .contextMenu { menu(for: f) }
                }
            }
        }
        .listStyle(.sidebar)
        .overlay {
            if workspace.visibleFolders.isEmpty {
                VStack(spacing: 8) {
                    Text("No planner folders").foregroundStyle(.secondary)
                    Button("New Planner Folder…") { workspace.newFolder() }
                }
            }
        }
    }

    /// An ordinary folder inside a planner folder (an item folder or a group of items).
    func isInsidePlanner(_ f: FolderNode) -> Bool {
        workspace.plannerFolders.contains { f.relPath.hasPrefix($0.relPath + "/") }
    }

    @ViewBuilder func menu(for f: FolderNode) -> some View {
        if f.isPlanner {
            Button("New Feature…") { workspace.newItem(type: .feature, in: f.relPath) }
            Button("New Bug…") { workspace.newItem(type: .bug, in: f.relPath) }
            Button("New Task…") { workspace.newItem(type: .task, in: f.relPath) }
            Divider()
            Menu("Kind") {
                ForEach([FolderKind.features, .bugs, .tasks, .mixed], id: \.self) { k in
                    Button { workspace.setFolderKind(f.relPath, k) } label: {
                        if k == f.kind { Label(k.label, systemImage: "checkmark") } else { Text(k.label) }
                    }
                }
            }
            Button("Assign Missing IDs") { workspace.assignMissingIDs(in: f.relPath) }
            Button(f.hasInstructions ? "Update Agent Instructions" : "Write Agent Instructions") { workspace.writeInstructions(f.relPath) }
            Divider()
            Button("New Planner Folder Inside…") { workspace.newFolder(parent: f.relPath) }
            if f.parent != nil {
                Button("Move to Top Level") { workspace.moveFolder(f.relPath, into: nil) }
            }
            if workspace.canMigratePlans(f) {
                Button("Move to \(Workspace.sibling(of: f.relPath))") { workspace.migratePlans(f.relPath) }
            }
        } else {
            Button("Make Planner Folder") { workspace.adoptFolder(f.relPath) }
            Button("New Planner Folder Inside…") { workspace.newFolder(parent: f.relPath) }
            Divider()
            // A component (backend, gui…) can have its own spec and plans (FEAT-0018).
            Button("Add spec.md") { workspace.newSpec(in: f.relPath) }
                .disabled(workspace.hasSpec(inFolder: f.relPath) || isInsidePlanner(f))
            Button("Set Up as Component (spec.md and plans)") { workspace.initialize(f.relPath) }
                .disabled(isInsidePlanner(f))
        }
        Divider()
        Button("Reveal in Finder") { NSWorkspace.shared.activateFileViewerSelecting([workspace.url(for: f.relPath)]) }
    }
}

struct FolderRow: View {
    let folder: FolderNode

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: folder.kind.symbol)
                .foregroundStyle(Color(nsColor: folder.kind.color))
                .frame(width: 16)
            Text(folder.name).lineLimit(1).accessibilityIdentifier("folder:\(folder.relPath)")
            Spacer(minLength: 4)
            if folder.isPlanner {
                if !folder.hasInstructions {
                    Image(systemName: "doc.badge.ellipsis").foregroundStyle(.orange).font(.caption)
                        .help("No AGENTS.md yet. Right-click › Write Agent Instructions.")
                }
                Text(countLabel).font(.caption).monospacedDigit().foregroundStyle(.secondary)
            }
        }
        .padding(.leading, CGFloat(folder.depth) * 14)
        .opacity(folder.isPlanner ? 1 : 0.45)
        .help(help)
    }

    var countLabel: String {
        var parts: [String] = []
        if folder.featureCount > 0 { parts.append("\(folder.featureCount)F") }
        if folder.bugCount > 0 { parts.append("\(folder.bugCount)B") }
        if folder.unknownCount > 0 { parts.append("\(folder.unknownCount)?") }
        return parts.joined(separator: " ")
    }

    var help: String {
        guard folder.isPlanner else { return "\(folder.relPath) — not a planner folder" }
        let how = folder.detectedBy == "marker" ? "marked by .planner.toml" : folder.detectedBy == "name" ? "found by its name" : "found by its items"
        return "\(folder.relPath) — \(folder.kind.label), \(how)"
    }
}

// MARK: Items

struct ItemListView: View {
    @ObservedObject var workspace: Workspace
    @ObservedObject var settings = AppSettings.shared

    var folder: FolderNode? { workspace.folder(workspace.selectedFolder) }
    /// The selected items, in list order.
    var selectedItems: [ItemSummary] { workspace.items.filter { workspace.selectedItemPaths.contains($0.mdPath) } }

    var body: some View {
        VStack(spacing: 0) {
            QuickActionBar(model: workspace.chat, workspace: workspace)
            Divider()
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField("Filter items", text: $workspace.filterText)
                    .textFieldStyle(.plain)
                    .accessibilityIdentifier("filterItems")
                if !workspace.filterText.isEmpty {
                    Button { workspace.filterText = "" } label: { Image(systemName: "xmark.circle.fill") }.buttonStyle(.borderless)
                }
                ItemFilterMenu(workspace: workspace)
            }
            .padding(.horizontal, 10).padding(.vertical, 6)
            Divider()
            if workspace.itemFilter != .all, let folder, folder.isPlanner {
                let hidden = workspace.items.count - workspace.statusFilteredItems.count
                HStack(spacing: 4) {
                    Text(workspace.itemFilter == .open ? "\(hidden) done item\(hidden == 1 ? "" : "s") hidden" : "Showing done items only")
                        .font(.caption).foregroundStyle(.secondary)
                    Spacer()
                    Button("Show All") { workspace.itemFilter = .all }
                        .buttonStyle(.borderless).font(.caption)
                }
                .padding(.horizontal, 10).padding(.vertical, 4)
                .background(Color.accentColor.opacity(0.08))
                Divider()
            }
            if let folder, folder.isPlanner {
                if workspace.selectedItemPaths.count > 1 { selectionBar }
                List(selection: $workspace.selectedItemPaths) {
                    ForEach(workspace.filteredItems, id: \.mdPath) { item in
                        ItemRow(item: item, duplicate: workspace.duplicates.contains { $0.mdPaths.contains(item.mdPath) })
                            .draggable(SidebarDrag.itemPrefix + item.mdPath)
                            .tag(item.mdPath)
                    }
                }
                .listStyle(.sidebar)
                .contextMenu(forSelectionType: String.self) { paths in
                    let picked = workspace.items.filter { paths.contains($0.mdPath) }
                    if picked.count == 1 { menu(for: picked[0]) } else if picked.count > 1 { bulkMenu(for: picked) }
                } primaryAction: { paths in
                    if paths.count == 1, let p = paths.first { workspace.open(p) }
                }
                // One selected item opens; selecting several (⌘-click, ⇧-click) leaves the editor alone.
                .onChange(of: workspace.selectedItemPaths) { _, paths in
                    if paths.count == 1, let p = paths.first, workspace.selected?.path != p { workspace.open(p) }
                }
                .onChange(of: workspace.selected?.path) { _, path in
                    guard let path, !workspace.selectedItemPaths.contains(path) else { return }
                    workspace.selectedItemPaths = [path]
                }
                .onAppear {
                    if workspace.selectedItemPaths.isEmpty, let p = workspace.selected?.path { workspace.selectedItemPaths = [p] }
                }
                .overlay {
                    if workspace.items.isEmpty {
                        VStack(spacing: 8) {
                            Text("No items in \(folder.name)").foregroundStyle(.secondary)
                            HStack {
                                ForEach(ItemType.allCases.filter { folder.kind.accepts($0) }, id: \.self) { t in
                                    Button("New \(t.label)…") { workspace.newItem(type: t) }
                                }
                            }
                        }
                    }
                }
            } else {
                Text(folder == nil ? "Select a planner folder" : "“\(folder!.name)” isn't a planner folder.\nRight-click it to make it one.")
                    .multilineTextAlignment(.center)
                    .foregroundStyle(.secondary).font(.callout)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    /// Shown while several items are selected (FEAT-0016): approve or withdraw them in one step. One row when the
    /// sidebar is wide enough, two when it isn't.
    var selectionBar: some View {
        let picked = selectedItems.filter { $0.itemType != nil }
        let toApprove = picked.filter { !itemIsApproved(item: $0) }.count
        let toWithdraw = picked.count - toApprove
        let count = Text("\(workspace.selectedItemPaths.count) selected").font(.caption.weight(.medium)).fixedSize()
        let approve = Button("Approve") { workspace.setApproved(paths: picked.map(\.mdPath), true) }
            .fixedSize()
            .disabled(toApprove == 0)
            .help(toApprove == 0 ? "All selected items are approved." : "Approve \(toApprove) item\(toApprove == 1 ? "" : "s") for implementation (⌥⌘A)")
        let withdraw = Button("Withdraw") { workspace.setApproved(paths: picked.map(\.mdPath), false) }
            .fixedSize()
            .disabled(toWithdraw == 0)
            .help(toWithdraw == 0 ? "None of the selected items are approved." : "Withdraw approval for \(toWithdraw) item\(toWithdraw == 1 ? "" : "s")")
        let clear = Button { workspace.selectedItemPaths = workspace.selected.map { [$0.path] } ?? [] } label: {
            Image(systemName: "xmark.circle.fill")
        }
            .buttonStyle(.borderless)
            .help("Clear the selection")
            .accessibilityLabel("Clear the selection")
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 6) { count; Spacer(minLength: 2); approve; withdraw; clear }
            VStack(alignment: .leading, spacing: 4) {
                HStack { count; Spacer(minLength: 2); clear }
                HStack(spacing: 6) { approve; withdraw }
            }
        }
        .controlSize(.small)
        .padding(.horizontal, 10).padding(.vertical, 5)
        .background(Color.accentColor.opacity(0.1))
    }

    /// Right-click on several selected items (FEAT-0016).
    @ViewBuilder func bulkMenu(for picked: [ItemSummary]) -> some View {
        let typed = picked.filter { $0.itemType != nil }
        let paths = typed.map(\.mdPath)
        let toApprove = typed.filter { !itemIsApproved(item: $0) }.count
        let toWithdraw = typed.count - toApprove
        Button("Approve \(toApprove) Item\(toApprove == 1 ? "" : "s") for Implementation") { workspace.setApproved(paths: paths, true) }
            .disabled(toApprove == 0)
        Button("Withdraw Approval for \(toWithdraw) Item\(toWithdraw == 1 ? "" : "s")") { workspace.setApproved(paths: paths, false) }
            .disabled(toWithdraw == 0)
        let bugs = typed.filter { $0.itemType == .bug }
        if !bugs.isEmpty {
            let toVerify = bugs.filter { !$0.isVerifiedBug }.count
            let verifiedCount = bugs.count - toVerify
            Button("Mark \(toVerify) Bug\(toVerify == 1 ? "" : "s") as Verified") { workspace.setVerified(paths: bugs.map(\.mdPath), true) }
                .disabled(toVerify == 0)
            Button("Mark \(verifiedCount) Bug\(verifiedCount == 1 ? "" : "s") as Not Verified") { workspace.setVerified(paths: bugs.map(\.mdPath), false) }
                .disabled(verifiedCount == 0)
        }
        Menu("Priority") {
            ForEach(priorities(), id: \.self) { p in
                Button { workspace.setPriority(paths: paths, p) } label: {
                    if typed.allSatisfy({ $0.priority == p }) { Label(p, systemImage: "checkmark") } else { Text(p) }
                }
            }
        }
        .disabled(typed.isEmpty)
        Divider()
        let ids = picked.compactMap(\.id)
        Button("Copy IDs") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(ids.joined(separator: "\n"), forType: .string) }
            .disabled(ids.isEmpty)
        Button("Reveal in Finder") { NSWorkspace.shared.activateFileViewerSelecting(picked.map { workspace.url(for: $0.mdPath) }) }
    }

    @ViewBuilder func menu(for item: ItemSummary) -> some View {
        Button("Open") { workspace.open(item.mdPath) }
        Button("Complete with AI") { workspace.completeWithAI(item.mdPath) }
            .disabled(workspace.chat.isRunning)
        if item.itemType != nil {
            if itemIsApproved(item: item) {
                Button("Withdraw Approval") { workspace.setApproved(item.mdPath, false) }
            } else {
                Button("Approve for Implementation") { workspace.setApproved(item.mdPath, true) }
            }
        }
        if item.itemType == .bug {
            Button(item.isVerifiedBug ? "Mark as Not Verified" : "Mark as Verified") { workspace.setVerified(paths: [item.mdPath], !item.isVerifiedBug) }
        }
        if let t = item.itemType {
            Menu("Status") {
                ForEach(statusesFor(itemType: t), id: \.self) { s in
                    Button { workspace.setStatus(item.mdPath, s) } label: {
                        if s == item.status { Label(s, systemImage: "checkmark") } else { Text(s) }
                    }
                }
            }
            Menu("Priority") {
                ForEach(priorities(), id: \.self) { p in
                    Button { workspace.setPriority(item.mdPath, p) } label: {
                        if p == item.priority { Label(p, systemImage: "checkmark") } else { Text(p) }
                    }
                }
            }
        }
        let targets = workspace.plannerFolders.filter { $0.relPath != item.folder && item.itemType.map($0.kind.accepts) ?? true }
        if !targets.isEmpty {
            Menu("Move To") {
                ForEach(targets, id: \.relPath) { f in Button(f.relPath) { workspace.moveItem(item.mdPath, to: f.relPath) } }
            }
        }
        Divider()
        if let id = item.id {
            Button("Copy ID") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(id, forType: .string) }
        }
        if item.itemDir == nil {
            Button("Convert to Item Folder") { workspace.convertToFolder(item.mdPath) }
        }
        if workspace.duplicates.contains(where: { $0.mdPaths.contains(item.mdPath) }) {
            Button("Give It a New ID") { workspace.renumber(item.mdPath) }
        }
        Divider()
        Button("Export as PDF…") { if let wc = workspace.windowController { Exporter.exportPDF(item.mdPath, from: wc) } }
        Button("Reveal in Finder") { NSWorkspace.shared.activateFileViewerSelecting([workspace.url(for: item.mdPath)]) }
    }
}

struct ItemRow: View {
    let item: ItemSummary
    var duplicate = false

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Image(systemName: item.itemType?.symbol ?? "doc.text")
                .foregroundStyle(item.itemType.map { Color(nsColor: $0.color) } ?? .secondary)
                .frame(width: 14)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 5) {
                    if let id = item.id {
                        Text(id).font(.system(.caption, design: .monospaced).weight(.semibold))
                            .accessibilityIdentifier("item:\(id)")
                            .foregroundStyle(duplicate ? Color.orange : .secondary)
                    } else {
                        Text("no id").font(.caption).foregroundStyle(.tertiary)
                    }
                    if let s = item.status { StatusChip(status: s) }
                    ProgressBadge(itemType: item.itemType, implementation: item.implementation, fix: item.fix, verified: item.verified, done: item.done)
                    if item.itemType != nil && !itemIsApproved(item: item) && !itemIsFinished(item: item) {
                        Image(systemName: "hand.raised.fill").font(.caption2).foregroundStyle(.orange)
                            .help("Not approved: agents won't implement it yet")
                            .accessibilityLabel("Not approved")
                    }
                    if item.attachmentCount > 0 {
                        Label("\(item.attachmentCount)", systemImage: "paperclip").font(.caption2).foregroundStyle(.secondary)
                    }
                }
                Text(item.title).lineLimit(2)
                if item.taskCount > 0 {
                    ProgressView(value: Double(item.doneCount), total: Double(item.taskCount))
                        .controlSize(.mini)
                        .help("\(item.doneCount) of \(item.taskCount) checklist items done")
                }
            }
        }
        .padding(.vertical, 2)
    }
}

// MARK: Drag and drop

/// Folders and items are dragged as strings with a prefix saying which they are.
enum SidebarDrag {
    static let folderPrefix = "planner-folder:"
    static let itemPrefix = "planner-item:"

    /// Handles a drop onto a folder (or onto the repo name when `target` is nil, meaning the top of the repo).
    @MainActor
    static func drop(_ payloads: [String], onto target: FolderNode?, workspace: Workspace) -> Bool {
        var handled = false
        for p in payloads {
            if p.hasPrefix(folderPrefix) {
                let rel = String(p.dropFirst(folderPrefix.count))
                let newParent = target?.relPath
                // Dropping a folder onto itself or its current parent does nothing.
                guard rel != newParent, workspace.folder(rel)?.parent != newParent || (target == nil && workspace.folder(rel)?.parent != nil) else { continue }
                workspace.moveFolder(rel, into: newParent)
                handled = true
            } else if p.hasPrefix(itemPrefix), let target, target.isPlanner {
                workspace.moveItem(String(p.dropFirst(itemPrefix.count)), to: target.relPath)
                handled = true
            }
        }
        return handled
    }
}

/// A folder row that can be dragged (planner folders) and accepts dropped folders and items.
struct FolderDropRow: View {
    @ObservedObject var workspace: Workspace
    let folder: FolderNode
    @State private var targeted = false

    var body: some View {
        let row = FolderRow(folder: folder)
            .dropDestination(for: String.self) { payloads, _ in
                SidebarDrag.drop(payloads, onto: folder, workspace: workspace)
            } isTargeted: { targeted = $0 }
            .background(targeted ? Color.accentColor.opacity(0.25) : .clear, in: RoundedRectangle(cornerRadius: 4))
        if folder.isPlanner {
            row.draggable(SidebarDrag.folderPrefix + folder.relPath) {
                Label(folder.name, systemImage: folder.kind.symbol).padding(4)
            }
        } else {
            row
        }
    }
}

/// Shows whether a feature is implemented or a bug is fixed and verified (FEAT-0008).
struct ProgressBadge: View {
    let itemType: ItemType?
    let implementation: String?
    let fix: String?
    let verified: Bool?
    var done: Bool? = nil

    var body: some View {
        switch itemType {
        case .feature?:
            switch implementation {
            case "done": badge("checkmark.circle.fill", .green, "Implemented")
            case "partial": badge("circle.lefthalf.filled", .blue, "Partly implemented")
            default: EmptyView()
            }
        case .bug?:
            HStack(spacing: 2) {
                switch fix {
                case "fixed": badge("wrench.and.screwdriver.fill", .green, "Fixed")
                case "in-progress": badge("wrench.and.screwdriver", .blue, "Fix in progress")
                case "wont-fix": badge("nosign", .gray, "Won't fix")
                default: EmptyView()
                }
                if verified == true { badge("checkmark.seal.fill", .green, "Verified") }
            }
        case .task?:
            if done == true { badge("checkmark.circle.fill", .green, "Done") }
        case nil:
            EmptyView()
        }
    }

    func badge(_ symbol: String, _ color: Color, _ help: String) -> some View {
        Image(systemName: symbol).font(.caption2).foregroundStyle(color).help(help).accessibilityLabel(help)
    }
}

/// All / Open / Done filter for the item list (FEAT-0010). Done means built, fixed or closed (see the core's
/// `item_is_finished`). The choice is remembered.
struct ItemFilterMenu: View {
    @ObservedObject var workspace: Workspace
    @ObservedObject var settings = AppSettings.shared

    var body: some View {
        let done = workspace.items.filter { itemIsFinished(item: $0) }.count
        let counts: [ItemFilter: Int] = [.all: workspace.items.count, .open: workspace.items.count - done, .done: done]
        Menu {
            ForEach(ItemFilter.allCases, id: \.self) { f in
                Button { workspace.itemFilter = f } label: {
                    let title = "\(f.title) (\(counts[f] ?? 0))"
                    if f == workspace.itemFilter { Label(title, systemImage: "checkmark") } else { Text(title) }
                }
            }
        } label: {
            Image(systemName: workspace.itemFilter == .all ? "line.3.horizontal.decrease.circle" : "line.3.horizontal.decrease.circle.fill")
                .foregroundStyle(workspace.itemFilter == .all ? Color.secondary : Color.accentColor)
        }
        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
        .help("Show all items, only open ones, or only done ones (⌥⌘D hides done items)")
        .accessibilityLabel("Item filter: \(workspace.itemFilter.title)")
    }
}
