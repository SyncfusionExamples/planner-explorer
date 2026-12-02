import AppKit
import MarkdownCore

/// FEAT-0019: the Planner keeps plans in `.plans`. A repo (or component) that still has a `plans` planner folder
/// can move it there in one step.
extension Workspace {
    static let plansDir = ".plans"
    static let legacyPlansDir = "plans"

    /// Can this folder be renamed to `.plans`? It must be a planner folder named `plans` that isn't nested in
    /// another planner folder, with no `.plans` next to it.
    func canMigratePlans(_ f: FolderNode) -> Bool {
        guard f.isPlanner, f.name == Self.legacyPlansDir else { return false }
        if let p = f.parent, plannerFolders.contains(where: { $0.relPath == p || p.hasPrefix($0.relPath + "/") }) { return false }
        return !FileManager.default.fileExists(atPath: url(for: Self.sibling(of: f.relPath)).path)
    }

    /// The repo's top-level `plans` folder, when it can still be moved to `.plans`.
    var legacyPlansFolder: FolderNode? {
        folders.first { $0.depth == 0 && $0.relPath == Self.legacyPlansDir && canMigratePlans($0) }
    }

    private static let dismissedKey = "plansMigrationBanner.dismissed"
    /// The "move plans to .plans" banner, unless it was closed for this repo.
    var showsPlansMigrationBanner: Bool {
        guard legacyPlansFolder != nil else { return false }
        let dismissed = UserDefaults.standard.stringArray(forKey: Self.dismissedKey) ?? []
        return !dismissed.contains(RepoLists.normalize(rootURL.path))
    }

    func dismissPlansMigrationBanner() {
        var dismissed = UserDefaults.standard.stringArray(forKey: Self.dismissedKey) ?? []
        dismissed.append(RepoLists.normalize(rootURL.path))
        UserDefaults.standard.set(Array(dismissed.suffix(200)), forKey: Self.dismissedKey)
        objectWillChange.send()
    }

    /// Renames the `plans` planner folder at `rel` to `.plans`. Open tabs inside it follow (dirty ones are saved
    /// first) and the selection moves with it.
    func migratePlans(_ rel: String = Workspace.legacyPlansDir) {
        for doc in tabs where doc.path.hasPrefix(rel + "/") && doc.isDirty { doc.save() }
        let parent = (rel as NSString).deletingLastPathComponent
        do {
            let node = try repo.migratePlansFolder(dir: parent.isEmpty ? nil : parent)
            for doc in tabs where doc.path.hasPrefix(rel + "/") {
                doc.relocate(to: node.relPath + doc.path.dropFirst(rel.count))
            }
            let selected = selectedFolder
            refresh()
            if let s = selected, s == rel || s.hasPrefix(rel + "/") {
                selectedFolder = node.relPath + s.dropFirst(rel.count)
            }
            windowController?.flash("Moved “\(rel)” to “\(node.relPath)”. Commit the rename so others get it too.")
        } catch { report(error) }
    }

    /// `a/plans` → `a/.plans`.
    static func sibling(of rel: String) -> String {
        let parent = (rel as NSString).deletingLastPathComponent
        return parent.isEmpty ? plansDir : parent + "/" + plansDir
    }

    /// Where a saved path that pointed into a `plans` folder lives after the move to `.plans`, if it does.
    func migratedPath(_ path: String) -> String? {
        var parts = path.split(separator: "/", omittingEmptySubsequences: false).map(String.init)
        guard let i = parts.firstIndex(of: Self.legacyPlansDir) else { return nil }
        parts[i] = Self.plansDir
        let moved = parts.joined(separator: "/")
        return FileManager.default.fileExists(atPath: url(for: moved).path) ? moved : nil
    }
}
