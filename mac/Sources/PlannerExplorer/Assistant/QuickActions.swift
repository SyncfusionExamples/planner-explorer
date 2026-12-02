// SPDX-License-Identifier: Apache-2.0
import SwiftUI

/// Ready-made assistant requests that prepare items for machine execution and keep their progress true. The
/// prompts themselves live in the Rust core, so every front end asks the same thing.
enum QuickAction: String, CaseIterable, Identifiable {
    case complete, checkProgress, checkFolder, expand

    var id: String { rawValue }

    /// The actions in the quick-action bar above the item list and in the Assistant menu. Expand Spec lives in the
    /// editor's action strip and the Item menu instead.
    static let barCases: [QuickAction] = [.complete, .checkProgress, .checkFolder]

    var title: String {
        switch self {
        case .complete: return "Complete with AI"
        case .checkProgress: return "Check Progress"
        case .checkFolder: return "Check Folder"
        case .expand: return "Expand Spec"
        }
    }

    var symbol: String {
        switch self {
        case .complete: return "wand.and.stars"
        case .checkProgress: return "checklist.checked"
        case .checkFolder: return "folder.badge.gearshape"
        case .expand: return "sparkles"
        }
    }

    var help: String {
        switch self {
        case .complete: return "The assistant asks clarifying questions, then fills in the item or spec so it is unambiguous, complete and testable (⌥⌘I)"
        case .checkProgress: return "Compare an approved item's checklists with the code and check what is fully implemented"
        case .checkFolder: return "Check Progress for every open, approved item in the selected planner folder, with one review at the end"
        case .expand: return "Send the Expand Spec instruction from Settings › AI for the open item or spec; the assistant asks questions, then proposes edits (⌥⌘E)"
        }
    }

    /// Can the action run now?
    @MainActor
    func isAvailable(_ ws: Workspace) -> Bool {
        switch self {
        case .complete, .checkProgress:
            guard let doc = ws.selected, !doc.isPendingNewFile else { return false }
            return self == .complete || doc.info.itemType != nil
        case .expand:
            guard let doc = ws.selected, !doc.isPendingNewFile, !doc.inReview else { return false }
            return ws.chat.hasKey
        case .checkFolder:
            guard let f = ws.selectedFolder else { return false }
            return ws.folder(f)?.isPlanner == true
        }
    }
}

extension Workspace {
    /// Runs a quick action in the assistant panel, showing the panel first.
    func runQuickAction(_ a: QuickAction) {
        guard !chat.isRunning else { NSSound.beep(); return }
        guard a.isAvailable(self) else { NSSound.beep(); return }
        chatVisible = true
        chat.run(a)
    }

    /// Complete with AI for an item or spec, opening it first when it isn't the selected tab.
    func completeWithAI(_ path: String? = nil) {
        if let path, selected?.path != path { open(path) }
        runQuickAction(.complete)
    }
}
