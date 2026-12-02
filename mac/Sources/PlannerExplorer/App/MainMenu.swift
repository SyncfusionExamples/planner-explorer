// SPDX-License-Identifier: Apache-2.0
import AppKit

/// Builds the main menu bar. Workspace actions are nil-targeted and reach the key window's controller via the responder chain.
@MainActor
enum MainMenu {
    static func build(delegate: AppDelegate) -> NSMenu {
        let main = NSMenu()

        // App
        let app = submenu(main, "Planner Explorer")
        app.addItem(item("About Planner Explorer", #selector(AppDelegate.showAbout(_:)), target: delegate))
        app.addItem(item("Acknowledgements", #selector(AppDelegate.showAcknowledgements(_:)), target: delegate))
        app.addItem(.separator())
        app.addItem(item("Settings…", #selector(AppDelegate.showSettings(_:)), ",", target: delegate))
        app.addItem(.separator())
        let services = NSMenuItem(title: "Services", action: nil, keyEquivalent: "")
        services.submenu = NSMenu(title: "Services")
        NSApp.servicesMenu = services.submenu
        app.addItem(services)
        app.addItem(.separator())
        app.addItem(item("Hide Planner Explorer", #selector(NSApplication.hide(_:)), "h"))
        app.addItem(item("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h", [.command, .option]))
        app.addItem(item("Show All", #selector(NSApplication.unhideAllApplications(_:))))
        app.addItem(.separator())
        app.addItem(item("Quit Planner Explorer", #selector(NSApplication.terminate(_:)), "q"))

        // File
        let file = submenu(main, "File")
        file.addItem(item("New Item…", #selector(WorkspaceWindowController.newDocument(_:)), "n"))
        file.addItem(item("New Feature…", #selector(WorkspaceWindowController.newFeature(_:)), "f", [.command, .shift]))
        file.addItem(item("New Bug…", #selector(WorkspaceWindowController.newBug(_:)), "b", [.command, .shift]))
        file.addItem(item("New Task…", #selector(WorkspaceWindowController.newTask(_:)), "t", [.command, .shift]))
        file.addItem(item("New Planner Folder…", #selector(WorkspaceWindowController.newPlannerFolder(_:)), "n", [.command, .option]))
        file.addItem(.separator())
        file.addItem(item("Export as PDF…", #selector(WorkspaceWindowController.exportPDF(_:)), "e", [.command, .shift]))
        file.addItem(.separator())
        file.addItem(item("Open Repo…", #selector(AppDelegate.openRepoPanel(_:)), "o", target: delegate))
        let openNew = item("Open Repo in New Window…", #selector(AppDelegate.openRepoPanel(_:)), "o", [.command, .option], target: delegate)
        openNew.tag = 1
        file.addItem(openNew)
        let recent = NSMenuItem(title: "Open Recent", action: nil, keyEquivalent: "")
        recent.submenu = NSMenu(title: "Open Recent")
        recent.submenu?.delegate = RecentMenu.shared
        file.addItem(recent)
        let favorites = NSMenuItem(title: "Open Favorite", action: nil, keyEquivalent: "")
        favorites.submenu = NSMenu(title: "Open Favorite")
        favorites.submenu?.delegate = FavoritesMenu.shared
        file.addItem(favorites)
        file.addItem(item("Add Repo to Favorites", #selector(WorkspaceWindowController.toggleFavoriteRepo(_:)), "d"))
        file.addItem(.separator())
        file.addItem(item("Close Tab", #selector(WorkspaceWindowController.closeTab(_:)), "w"))
        file.addItem(item("Close Window", #selector(NSWindow.performClose(_:)), "w", [.command, .shift]))
        file.addItem(item("Save", #selector(WorkspaceWindowController.saveDocument(_:)), "s"))

        // Item
        let itemMenu = submenu(main, "Item")
        itemMenu.addItem(item("Approve for Implementation", #selector(WorkspaceWindowController.toggleApproval(_:)), "a", [.command, .option]))
        itemMenu.addItem(item("Mark as Verified", #selector(WorkspaceWindowController.toggleVerified(_:)), "v", [.command, .option]))
        let complete = item("Complete with AI", #selector(WorkspaceWindowController.runQuickAction(_:)))
        complete.representedObject = QuickAction.complete.rawValue
        complete.toolTip = QuickAction.complete.help
        itemMenu.addItem(complete)
        let expand = item("Expand Spec", #selector(WorkspaceWindowController.runQuickAction(_:)), "e", [.command, .option])
        expand.representedObject = QuickAction.expand.rawValue
        expand.toolTip = QuickAction.expand.help
        expand.image = NSImage(systemSymbolName: QuickAction.expand.symbol, accessibilityDescription: nil)
        itemMenu.addItem(expand)
        itemMenu.addItem(.separator())
        itemMenu.addItem(item("Attach Files…", #selector(WorkspaceWindowController.attachFiles(_:)), "a", [.command, .shift]))
        itemMenu.addItem(item("Convert to Item Folder", #selector(WorkspaceWindowController.convertToItemFolder(_:))))
        itemMenu.addItem(.separator())
        itemMenu.addItem(item("Assign Missing IDs in Folder", #selector(WorkspaceWindowController.assignMissingIDs(_:))))
        itemMenu.addItem(item("Update Agent Instructions in Folder", #selector(WorkspaceWindowController.updateAgentInstructions(_:))))
        itemMenu.addItem(.separator())
        itemMenu.addItem(item("Rescan Repo", #selector(WorkspaceWindowController.rescanRepo(_:)), "r", [.command, .shift]))

        // Edit
        let edit = submenu(main, "Edit")
        edit.addItem(item("Undo", Selector(("undo:")), "z"))
        edit.addItem(item("Redo", Selector(("redo:")), "z", [.command, .shift]))
        edit.addItem(.separator())
        edit.addItem(item("Cut", #selector(NSText.cut(_:)), "x"))
        edit.addItem(item("Copy", #selector(NSText.copy(_:)), "c"))
        edit.addItem(item("Paste", #selector(NSText.paste(_:)), "v"))
        edit.addItem(item("Paste as Plain Text", #selector(NSTextView.pasteAsPlainText(_:)), "v", [.command, .option, .shift]))
        edit.addItem(item("Delete", #selector(NSText.delete(_:))))
        edit.addItem(item("Select All", #selector(NSText.selectAll(_:)), "a"))
        edit.addItem(.separator())
        let find = NSMenuItem(title: "Find", action: nil, keyEquivalent: "")
        let findMenu = NSMenu(title: "Find")
        findMenu.addItem(item("Find…", #selector(WorkspaceWindowController.showFind(_:)), "f"))
        findMenu.addItem(item("Find and Replace…", #selector(WorkspaceWindowController.showReplace(_:)), "f", [.command, .option]))
        findMenu.addItem(item("Find Next", #selector(WorkspaceWindowController.findNext(_:)), "g"))
        findMenu.addItem(item("Find Previous", #selector(WorkspaceWindowController.findPrevious(_:)), "g", [.command, .shift]))
        find.submenu = findMenu
        edit.addItem(find)
        let spelling = NSMenuItem(title: "Spelling and Grammar", action: nil, keyEquivalent: "")
        let spellMenu = NSMenu(title: "Spelling and Grammar")
        spellMenu.addItem(item("Show Spelling and Grammar", #selector(NSText.showGuessPanel(_:)), ":"))
        spellMenu.addItem(item("Check Document Now", #selector(NSText.checkSpelling(_:)), ";"))
        spellMenu.addItem(.separator())
        spellMenu.addItem(item("Check Spelling While Typing", #selector(NSTextView.toggleContinuousSpellChecking(_:))))
        spellMenu.addItem(item("Check Grammar With Spelling", #selector(NSTextView.toggleGrammarChecking(_:))))
        spelling.submenu = spellMenu
        edit.addItem(spelling)
        edit.addItem(.separator())
        edit.addItem(item("Emoji & Symbols", #selector(NSApplication.orderFrontCharacterPalette(_:)), " ", [.command, .control]))

        // Format
        let format = submenu(main, "Format")
        for cmd in [FormatCommand.bold, .italic, .strikethrough, .inlineCode, .link, .image, .imageLink] { format.addItem(cmd.menuItem()) }
        format.addItem(.separator())
        let heading = NSMenuItem(title: "Heading", action: nil, keyEquivalent: "")
        let headingMenu = NSMenu(title: "Heading")
        for cmd in [FormatCommand.heading1, .heading2, .heading3, .heading4, .heading5, .heading6, .paragraph] { headingMenu.addItem(cmd.menuItem()) }
        heading.submenu = headingMenu
        format.addItem(heading)
        format.addItem(.separator())
        for cmd in [FormatCommand.bulletList, .numberedList, .taskList, .toggleTask, .blockquote, .codeBlock, .horizontalRule] { format.addItem(cmd.menuItem()) }
        format.addItem(.separator())
        let table = NSMenuItem(title: "Table", action: nil, keyEquivalent: "")
        table.submenu = tableMenu()
        format.addItem(table)
        format.addItem(.separator())
        let insert = NSMenuItem(title: "Insert", action: nil, keyEquivalent: "")
        let insertMenu = NSMenu(title: "Insert")
        let alert = NSMenuItem(title: "Alert", action: nil, keyEquivalent: "")
        alert.image = NSImage(systemSymbolName: "exclamationmark.bubble", accessibilityDescription: nil)
        alert.submenu = NSMenu(title: "Alert")
        for cmd in FormatCommand.alerts { alert.submenu?.addItem(cmd.menuItem()) }
        insertMenu.addItem(alert)
        for cmd in [FormatCommand.mermaid, .math, .footnote, .frontMatter, .toc, .details, .date, .time] { insertMenu.addItem(cmd.menuItem()) }
        insert.submenu = insertMenu
        format.addItem(insert)
        format.addItem(.separator())
        for cmd in [FormatCommand.indent, .outdent, .moveLineUp, .moveLineDown] { format.addItem(cmd.menuItem()) }

        // View
        let view = submenu(main, "View")
        view.addItem(item("Toggle Preview", #selector(WorkspaceWindowController.togglePreview(_:)), "/"))
        view.addItem(item("Side-by-Side Preview", #selector(WorkspaceWindowController.toggleSideBySide(_:)), "/", [.command, .control]))
        view.addItem(item("Show Images and Diagrams Inline", #selector(WorkspaceWindowController.toggleInlineRendering(_:)), "/", [.command, .option]))
        view.addItem(item("Show Other Folders", #selector(WorkspaceWindowController.toggleOtherFolders(_:))))
        view.addItem(item("Hide Done Items", #selector(WorkspaceWindowController.toggleHideDone(_:)), "d", [.command, .option]))
        let itemsMenu = NSMenuItem(title: "Items", action: nil, keyEquivalent: "")
        itemsMenu.submenu = NSMenu(title: "Items")
        for f in ItemFilter.allCases {
            let i = item(f.title, #selector(WorkspaceWindowController.setItemFilter(_:)))
            i.representedObject = f.rawValue
            itemsMenu.submenu?.addItem(i)
        }
        view.addItem(itemsMenu)
        view.addItem(.separator())
        view.addItem(item("Toggle Sidebar", #selector(WorkspaceWindowController.toggleSidebarSection(_:)), "s", [.command, .control]))
        view.addItem(item("Toggle Assistant Panel", #selector(WorkspaceWindowController.toggleClaudePanel(_:)), "l", [.command, .shift]))
        view.addItem(.separator())
        view.addItem(item("Show Next Tab", #selector(WorkspaceWindowController.nextTab(_:)), "\t", .control))
        view.addItem(item("Show Previous Tab", #selector(WorkspaceWindowController.previousTab(_:)), "\t", [.control, .shift]))
        view.addItem(item("Select Next Tab", #selector(WorkspaceWindowController.nextTab(_:)), "]", [.command, .shift]))
        view.addItem(item("Select Previous Tab", #selector(WorkspaceWindowController.previousTab(_:)), "[", [.command, .shift]))
        view.addItem(.separator())
        view.addItem(item("Show Toolbar", #selector(NSWindow.toggleToolbarShown(_:))))
        view.addItem(item("Customize Toolbar…", #selector(NSWindow.runToolbarCustomizationPalette(_:))))
        view.addItem(.separator())
        view.addItem(item("Enter Full Screen", #selector(NSWindow.toggleFullScreen(_:)), "f", [.command, .control]))

        // Assistant (OpenRouter)
        let claude = submenu(main, "Assistant")
        claudeMenuItem = main.items.last
        claude.addItem(item("Toggle Assistant Panel", #selector(WorkspaceWindowController.toggleClaudePanel(_:)), "l", [.command, .shift]))
        claude.addItem(item("Ask Assistant About Selection", #selector(WorkspaceWindowController.askClaudeAboutSelection(_:)), "l"))
        claude.addItem(.separator())
        for a in QuickAction.barCases {
            let i = item(a.title, #selector(WorkspaceWindowController.runQuickAction(_:)))
            i.representedObject = a.rawValue
            i.toolTip = a.help
            if a == .complete { i.keyEquivalent = "i"; i.keyEquivalentModifierMask = [.command, .option] }
            claude.addItem(i)
        }
        claude.addItem(.separator())
        claude.addItem(item("New Conversation", #selector(WorkspaceWindowController.deleteCurrentSession(_:)), "\u{8}", [.command, .control]))

        // Window
        let window = submenu(main, "Window")
        window.addItem(item("Minimize", #selector(NSWindow.performMiniaturize(_:)), "m"))
        window.addItem(item("Zoom", #selector(NSWindow.performZoom(_:))))
        window.addItem(.separator())
        window.addItem(item("Bring All to Front", #selector(NSApplication.arrangeInFront(_:))))
        NSApp.windowsMenu = window

        NSApp.helpMenu = submenu(main, "Help")

        return main
    }

    static var claudeMenuItem: NSMenuItem?

    /// The first item with this title anywhere in the main menu.
    static func find(title: String, in menu: NSMenu? = NSApp.mainMenu) -> NSMenuItem? {
        for item in menu?.items ?? [] {
            if item.title == title { return item }
            if let found = find(title: title, in: item.submenu) { return found }
        }
        return nil
    }

    static func tableMenu() -> NSMenu {
        let m = NSMenu(title: "Table")
        for cmd in [FormatCommand.table, .formatTable, .convertToTable] { m.addItem(cmd.menuItem()) }
        for group in EditorController.tableMenuLayout {
            m.addItem(.separator())
            for op in group where op != .format {
                let i = NSMenuItem(title: op.title, action: #selector(WorkspaceWindowController.performTableOperation(_:)), keyEquivalent: "")
                i.representedObject = op.rawValue
                m.addItem(i)
            }
        }
        return m
    }

    private static func submenu(_ main: NSMenu, _ title: String) -> NSMenu {
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        let menu = NSMenu(title: title)
        item.submenu = menu
        main.addItem(item)
        return menu
    }

    private static func item(_ title: String, _ action: Selector?, _ key: String = "", _ mods: NSEvent.ModifierFlags = .command, target: AnyObject? = nil) -> NSMenuItem {
        let i = NSMenuItem(title: title, action: action, keyEquivalent: key)
        i.keyEquivalentModifierMask = key.isEmpty ? [] : mods
        i.target = target
        return i
    }
}

/// File › Open Recent, filled from the recently opened repos.
@MainActor
final class RecentMenu: NSObject, NSMenuDelegate {
    static let shared = RecentMenu()

    nonisolated func menuNeedsUpdate(_ menu: NSMenu) {
        MainActor.assumeIsolated {
            menu.removeAllItems()
            for path in RecentRepos.all {
                let item = NSMenuItem(title: (path as NSString).abbreviatingWithTildeInPath, action: #selector(AppDelegate.openRecentRepo(_:)), keyEquivalent: "")
                item.representedObject = path
                item.target = AppDelegate.shared
                item.image = NSWorkspace.shared.icon(forFile: path)
                item.image?.size = NSSize(width: 16, height: 16)
                menu.addItem(item)
            }
            if menu.items.isEmpty {
                let none = NSMenuItem(title: "No Recent Repos", action: nil, keyEquivalent: "")
                none.isEnabled = false
                menu.addItem(none)
            } else {
                menu.addItem(.separator())
                let clear = NSMenuItem(title: "Clear Menu", action: #selector(clearRecents(_:)), keyEquivalent: "")
                clear.target = self
                menu.addItem(clear)
            }
        }
    }

    @objc func clearRecents(_ sender: Any?) { RepoLists.shared.clearRecents() }
}

/// File › Open Favorite, filled from the favorite repos (FEAT-0014).
@MainActor
final class FavoritesMenu: NSObject, NSMenuDelegate {
    static let shared = FavoritesMenu()

    nonisolated func menuNeedsUpdate(_ menu: NSMenu) {
        MainActor.assumeIsolated {
            menu.removeAllItems()
            for path in RepoLists.shared.favorites {
                let item = NSMenuItem(title: (path as NSString).abbreviatingWithTildeInPath, action: #selector(AppDelegate.openRecentRepo(_:)), keyEquivalent: "")
                item.representedObject = path
                item.target = AppDelegate.shared
                item.image = NSWorkspace.shared.icon(forFile: path)
                item.image?.size = NSSize(width: 16, height: 16)
                menu.addItem(item)
            }
            if menu.items.isEmpty {
                let none = NSMenuItem(title: "No Favorite Repos", action: nil, keyEquivalent: "")
                none.isEnabled = false
                menu.addItem(none)
            }
        }
    }
}
