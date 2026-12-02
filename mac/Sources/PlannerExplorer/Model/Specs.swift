import AppKit
import MarkdownCore

/// spec.md support (FEAT-0018): the repo's spec and component specs, and one-click setup.
enum SpecStyle {
    static let symbol = "scroll.fill"
    static let color = NSColor.systemTeal
}

extension Workspace {
    func spec(at path: String) -> SpecFile? { specs.first { $0.mdPath == path } }
    func isSpec(_ path: String) -> Bool { spec(at: path) != nil }
    var rootSpec: SpecFile? { specs.first { $0.dir.isEmpty } }

    /// What one-click setup would add to the repo: a spec.md, a plans folder, both, or nothing.
    var setupNeedsSpec: Bool { rootSpec == nil }
    var setupNeedsPlans: Bool { plannerFolders.isEmpty }

    private static let dismissedKey = "setupBanner.dismissed"
    /// The "set up this repo" banner, unless it was closed for this repo.
    var showsSetupBanner: Bool {
        guard setupNeedsSpec || setupNeedsPlans else { return false }
        let dismissed = UserDefaults.standard.stringArray(forKey: Self.dismissedKey) ?? []
        return !dismissed.contains(RepoLists.normalize(rootURL.path))
    }

    func dismissSetupBanner() {
        var dismissed = UserDefaults.standard.stringArray(forKey: Self.dismissedKey) ?? []
        dismissed.append(RepoLists.normalize(rootURL.path))
        UserDefaults.standard.set(Array(dismissed.suffix(200)), forKey: Self.dismissedKey)
        objectWillChange.send()
    }

    /// One-click setup of the repo (`dir` nil) or a component folder: spec.md and .plans/{features,bugs} where
    /// missing, with agent instructions. Opens the new spec.
    func initialize(_ dir: String? = nil) {
        do {
            let res = try repo.initialize(dir: dir)
            refresh()
            if let top = res.folders.first { selectedFolder = top.relPath }
            if let spec = res.spec { open(spec.mdPath) }
            var made: [String] = []
            if let spec = res.spec { made.append(spec.mdPath) }
            if let top = res.folders.first { made.append("\(top.relPath)/ with features and bugs folders") }
            let place = dir.map { "“\($0)”" } ?? repoName
            windowController?.flash(made.isEmpty ? "\(place) already has a spec.md and a planner folder." : "Created " + made.joined(separator: " and ") + ".")
        } catch { report(error) }
    }

    /// Adds a spec.md to the repo (`dir` nil) or a component folder and opens it.
    func newSpec(in dir: String? = nil) {
        do {
            let spec = try repo.createSpec(dir: dir)
            refresh()
            open(spec.mdPath)
            windowController?.flash("Created \(spec.mdPath).")
        } catch { report(error) }
    }

    /// Does this ordinary (non-planner) folder have a spec.md?
    func hasSpec(inFolder rel: String) -> Bool { specs.contains { $0.dir == rel } }
}
