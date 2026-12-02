import AppKit

/// Saved window state for session restore.
struct WindowSession: Codable {
    var root: String
    var tabs: [String]
    var selectedIndex: Int
    var selectedFolder: String?
    var sidebarVisible: Bool
    var chatVisible: Bool
    var mode: String?
    var frame: String?
}

enum SessionStore {
    static let key = "session.v1"

    static func save(_ sessions: [WindowSession]) {
        UserDefaults.standard.set(try? JSONEncoder().encode(sessions), forKey: key)
    }

    static func load() -> [WindowSession] {
        guard let data = UserDefaults.standard.data(forKey: key) else { return [] }
        return (try? JSONDecoder().decode([WindowSession].self, from: data)) ?? []
    }
}

/// What each repo looked like when a window switched away from it or closed (FEAT-0017): its open items, folder and panels,
/// so switching back picks up where you left off. Keyed by canonical repo root; the window frame isn't kept.
enum RepoStateStore {
    static let key = "repoStates.v1"
    static let maxRepos = 30

    static func save(_ s: WindowSession) {
        var all = loadAll()
        var s = s
        s.frame = nil
        s.root = RepoLists.normalize(s.root)
        all.removeAll { RepoLists.normalize($0.root) == s.root }
        all.insert(s, at: 0)
        UserDefaults.standard.set(try? JSONEncoder().encode(Array(all.prefix(maxRepos))), forKey: key)
    }

    /// Paths are compared normalized (`/private/tmp/x` and `/tmp/x` are the same repo).
    static func load(_ root: String) -> WindowSession? {
        let key = RepoLists.normalize(root)
        guard var s = loadAll().first(where: { RepoLists.normalize($0.root) == key }) else { return nil }
        s.root = root
        return s
    }

    private static func loadAll() -> [WindowSession] {
        guard let data = UserDefaults.standard.data(forKey: key) else { return [] }
        return (try? JSONDecoder().decode([WindowSession].self, from: data)) ?? []
    }
}

/// Favorite and recently opened repos (FEAT-0014), shared by every window: the sidebar's Favorites and Recents
/// tabs and File › Open Favorite / Open Recent. Paths are canonical repo roots; both lists are kept in UserDefaults.
@MainActor
final class RepoLists: ObservableObject {
    static let shared = RepoLists()
    static let favoritesKey = "favoriteRepos"
    static let recentsKey = "recentRepos"
    static let maxRecents = 15

    private let d: UserDefaults
    /// In the order the user arranged them.
    @Published private(set) var favorites: [String]
    /// Newest first.
    @Published private(set) var recents: [String]

    init(defaults: UserDefaults = .standard) {
        d = defaults
        favorites = RepoLists.unique(defaults.stringArray(forKey: RepoLists.favoritesKey) ?? [])
        recents = Array(RepoLists.unique(defaults.stringArray(forKey: RepoLists.recentsKey) ?? []).prefix(RepoLists.maxRecents))
    }

    private static func unique(_ a: [String]) -> [String] {
        var seen = Set<String>()
        return a.map(normalize).filter { !$0.isEmpty && seen.insert($0).inserted }
    }

    /// One spelling per folder (symlinks such as /tmp → /private/tmp resolved), so lists and the
    /// current repo compare equal.
    nonisolated static func normalize(_ path: String) -> String {
        guard !path.isEmpty else { return path }
        return URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL.path
    }

    func isFavorite(_ path: String) -> Bool { favorites.contains(RepoLists.normalize(path)) }

    func addFavorite(_ path: String) {
        let path = RepoLists.normalize(path)
        guard !path.isEmpty, !favorites.contains(path) else { return }
        favorites.append(path)
        d.set(favorites, forKey: RepoLists.favoritesKey)
    }

    func removeFavorite(_ path: String) {
        let path = RepoLists.normalize(path)
        favorites.removeAll { $0 == path }
        d.set(favorites, forKey: RepoLists.favoritesKey)
    }

    func toggleFavorite(_ path: String) {
        if isFavorite(path) { removeFavorite(path) } else { addFavorite(path) }
    }

    func moveFavorites(from offsets: IndexSet, to destination: Int) {
        var a = favorites
        let moving = offsets.sorted().map { a[$0] }
        for i in offsets.sorted(by: >) { a.remove(at: i) }
        let shift = offsets.filter { $0 < destination }.count
        a.insert(contentsOf: moving, at: min(max(0, destination - shift), a.count))
        favorites = a
        d.set(favorites, forKey: RepoLists.favoritesKey)
    }

    /// Records that a repo was opened: it moves to the top of Recents.
    func noteOpened(_ path: String) {
        let path = RepoLists.normalize(path)
        guard !path.isEmpty else { return }
        var a = recents.filter { $0 != path }
        a.insert(path, at: 0)
        recents = Array(a.prefix(RepoLists.maxRecents))
        d.set(recents, forKey: RepoLists.recentsKey)
    }

    func removeRecent(_ path: String) {
        let path = RepoLists.normalize(path)
        recents.removeAll { $0 == path }
        d.set(recents, forKey: RepoLists.recentsKey)
    }

    func clearRecents() {
        recents = []
        d.set(recents, forKey: RepoLists.recentsKey)
    }
}

/// Recently opened repos, newest first (File › Open Recent).
@MainActor
enum RecentRepos {
    static var all: [String] { RepoLists.shared.recents }
    static func add(_ path: String) {
        RepoLists.shared.noteOpened(path)
        NSDocumentController.shared.noteNewRecentDocumentURL(URL(fileURLWithPath: path, isDirectory: true))
    }
}

/// Where the app keeps its own data: ~/Library/Application Support/Planner (Claude sessions, pending reviews, logs).
/// Items, images and attachments always live in the repo.
enum AppPaths {
    static let support: URL = {
        let base: URL
        if let dir = ProcessInfo.processInfo.environment["PLANNER_EXPLORER_DATA_DIR"], !dir.isEmpty {
            base = URL(fileURLWithPath: dir, isDirectory: true)
        } else {
            base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("Planner Explorer", isDirectory: true)
        }
        try? FileManager.default.createDirectory(at: base, withIntermediateDirectories: true)
        return base
    }()

    /// A folder for one repo's app data, named from a hash of its path.
    static func repoData(_ root: URL) -> URL {
        var h: UInt64 = 1469598103934665603
        for b in root.path.utf8 { h = (h ^ UInt64(b)) &* 1099511628211 }
        let dir = support.appendingPathComponent("Repos/\(root.lastPathComponent)-\(String(h, radix: 36))", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }
}
