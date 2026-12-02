// SPDX-License-Identifier: Apache-2.0
import AppKit
import Combine
import MarkdownCore

/// User preferences, persisted in UserDefaults.
@MainActor
final class AppSettings: ObservableObject {
    static let shared = AppSettings()
    private let d = UserDefaults.standard

    // General
    /// Reopen the last repo and its open items at launch.
    @Published var restoreSession: Bool { didSet { d.set(restoreSession, forKey: "restoreSession") } }
    /// Opening a repo (Open Repo…, Open Recent, Open Favorite, the Favorites and Recents tabs) switches the current
    /// window to it instead of opening another window (FEAT-0017). Holding ⌥ does the opposite.
    @Published var openReposInSameWindow: Bool { didSet { d.set(openReposInSameWindow, forKey: "openReposInSameWindow") } }

    // Planner
    /// Show folders that aren't planner folders (greyed out) in the sidebar.
    @Published var showOtherFolders: Bool { didSet { d.set(showOtherFolders, forKey: "showOtherFolders") } }
    /// Give items without an id one (and fill in missing front matter) when their folder is opened.
    @Published var autoAssignIDs: Bool { didSet { d.set(autoAssignIDs, forKey: "autoAssignIDs") } }
    /// Which items the sidebar lists: all, only open ones (done/fixed hidden), or only finished ones.
    /// The tab at the top of the sidebar: the repo's folders, favorite repos or recent repos (FEAT-0014).
    @Published var sidebarTab: SidebarTab { didSet { d.set(sidebarTab.rawValue, forKey: "sidebarTab") } }
    /// Set `updated:` to today when an item is saved.
    @Published var autoUpdateDate: Bool { didSet { d.set(autoUpdateDate, forKey: "autoUpdateDate") } }

    // Editor
    @Published var fontName: String { didSet { d.set(fontName, forKey: "fontName") } }
    @Published var fontSize: Double { didSet { d.set(fontSize, forKey: "fontSize") } }
    @Published var lineHeight: Double { didSet { d.set(lineHeight, forKey: "lineHeight") } }
    @Published var softWrap: Bool { didSet { d.set(softWrap, forKey: "softWrap") } }
    @Published var lineNumbers: Bool { didSet { d.set(lineNumbers, forKey: "lineNumbers") } }
    @Published var tabWidth: Int { didSet { d.set(tabWidth, forKey: "tabWidth") } }
    @Published var useSpaces: Bool { didSet { d.set(useSpaces, forKey: "useSpaces") } }
    @Published var autoPair: Bool { didSet { d.set(autoPair, forKey: "autoPair") } }
    @Published var spellCheck: Bool { didSet { d.set(spellCheck, forKey: "spellCheck") } }
    @Published var grammarCheck: Bool { didSet { d.set(grammarCheck, forKey: "grammarCheck") } }
    @Published var autoFormatTables: Bool { didSet { d.set(autoFormatTables, forKey: "autoFormatTables") } }
    /// A small preview of an image when the pointer rests on its link (not shown while images are drawn inline).
    @Published var imageHoverPreview: Bool { didSet { d.set(imageHoverPreview, forKey: "imageHoverPreview") } }
    @Published var showTableToolbar: Bool { didSet { d.set(showTableToolbar, forKey: "showTableToolbar") } }

    // Preview
    @Published var previewTheme: String { didSet { d.set(previewTheme, forKey: "previewTheme") } } // system, light, dark
    @Published var customCSSPath: String { didSet { d.set(customCSSPath, forKey: "customCSSPath") } }
    @Published var showFrontMatter: Bool { didSet { d.set(showFrontMatter, forKey: "showFrontMatter") } }
    /// Off by default: loading a remote image tells its server when and where the item was viewed.
    @Published var loadRemoteImages: Bool { didSet { d.set(loadRemoteImages, forKey: "loadRemoteImages") } }
    /// Draw images, Mermaid diagrams and math blocks under their source in the editor (toolbar toggle).
    @Published var inlineRendering: Bool { didSet { d.set(inlineRendering, forKey: "inlineRendering") } }

    // Images
    @Published var convertImagesToPNG: Bool { didSet { d.set(convertImagesToPNG, forKey: "convertImagesToPNG") } }


    @Published var afterSessionRemoved: AfterSessionRemoved { didSet { d.set(afterSessionRemoved.rawValue, forKey: "afterSessionRemoved") } }

    enum ItemFilter: String, CaseIterable {
        case all, open, done
        var title: String {
            switch self {
            case .all: return "All Items"
            case .open: return "Open Items (Hide Done)"
            case .done: return "Done Items Only"
            }
        }
    }

    enum SidebarTab: String, CaseIterable, Identifiable {
        case folders, favorites, recents
        var id: String { rawValue }
        var title: String {
            switch self {
            case .folders: return "Folders"
            case .favorites: return "Favorites"
            case .recents: return "Recents"
            }
        }
        var symbol: String {
            switch self {
            case .folders: return "folder"
            case .favorites: return "star"
            case .recents: return "clock"
            }
        }
    }

    /// What becomes current when the current Claude session is deleted.
    enum AfterSessionRemoved: String, CaseIterable {
        /// An empty session (reusing one if there is one).
        case newSession
        /// The next older session in the list, else the next newer one.
        case nextSession
    }

    private init() {
        let d = UserDefaults.standard
        func v<T>(_ k: String, _ def: T) -> T { (d.object(forKey: k) as? T) ?? def }
        restoreSession = v("restoreSession", true)
        openReposInSameWindow = v("openReposInSameWindow", true)
        showOtherFolders = v("showOtherFolders", true)
        autoAssignIDs = v("autoAssignIDs", true)
        autoUpdateDate = v("autoUpdateDate", true)
        sidebarTab = SidebarTab(rawValue: v("sidebarTab", "folders")) ?? .folders
        fontName = v("fontName", "SF Mono")
        fontSize = v("fontSize", 14.0)
        lineHeight = v("lineHeight", 1.35)
        softWrap = v("softWrap", true)
        lineNumbers = v("lineNumbers", false)
        tabWidth = v("tabWidth", 4)
        useSpaces = v("useSpaces", true)
        autoPair = v("autoPair", true)
        spellCheck = v("spellCheck", true)
        grammarCheck = v("grammarCheck", false)
        autoFormatTables = v("autoFormatTables", true)
        imageHoverPreview = v("imageHoverPreview", true)
        showTableToolbar = v("showTableToolbar", true)
        previewTheme = v("previewTheme", "system")
        customCSSPath = v("customCSSPath", "")
        showFrontMatter = v("showFrontMatter", true)
        loadRemoteImages = v("loadRemoteImages", false)
        inlineRendering = v("inlineRendering", false)
        convertImagesToPNG = v("convertImagesToPNG", true)
        afterSessionRemoved = AfterSessionRemoved(rawValue: v("afterSessionRemoved", "newSession")) ?? .newSession
    }

    var indentUnit: String { useSpaces ? String(repeating: " ", count: max(tabWidth, 1)) : "\t" }

    var editorFont: NSFont {
        let size = CGFloat(fontSize)
        if fontName == "SF Mono" || fontName.isEmpty { return .monospacedSystemFont(ofSize: size, weight: .regular) }
        if fontName == "System" { return .systemFont(ofSize: size) }
        return NSFont(name: fontName, size: size) ?? .monospacedSystemFont(ofSize: size, weight: .regular)
    }
}

/// The core's All / Open / Done filter, with menu titles.
extension ItemFilter: @retroactive CaseIterable {
    public static var allCases: [ItemFilter] { [.all, .open, .done] }
    var rawValue: String {
        switch self {
        case .all: return "all"
        case .open: return "open"
        case .done: return "done"
        }
    }
    init?(rawValue: String) {
        switch rawValue {
        case "all": self = .all
        case "open": self = .open
        case "done": self = .done
        default: return nil
        }
    }
    var title: String {
        switch self {
        case .all: return "All Items"
        case .open: return "Open Items (Hide Done)"
        case .done: return "Done Items Only"
        }
    }
}
