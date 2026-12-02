import AppKit
import MarkdownCore

/// Checklists: clicking the `[ ]` / `[x]` of a task line toggles it. Checklists are how features and bugs
/// record progress, so this is the one todo behaviour kept from Just Notes.
extension EditorController {
    /// The range of `[ ]`/`[x]` in a task line (`- [ ] text`, `* [x] text`, `1. [ ] text`), or nil.
    static func checkboxRange(in line: String) -> NSRange? {
        let ns = line as NSString
        guard let rx = try? NSRegularExpression(pattern: #"^\s*(?:[-*+]|\d+[.)])\s+(\[[ xX]\])"#),
              let m = rx.firstMatch(in: line, range: NSRange(location: 0, length: ns.length)) else { return nil }
        return m.range(at: 1)
    }

    /// A click on the brackets of a task item toggles it. Returns true when handled.
    func handleTodoClick(at index: Int) -> Bool {
        guard textView.isEditable, index <= nsText.length, !scan.lineStarts.isEmpty else { return false }
        let line = scan.line(at: min(index, max(0, nsText.length - 1)))
        guard !scan.isInCodeOrFrontMatter(line: line) else { return false }
        let r = lineRange(line)
        guard NSMaxRange(r) <= nsText.length else { return false }
        var text = nsText.substring(with: r)
        while text.hasSuffix("\n") || text.hasSuffix("\r") { text.removeLast() }
        guard let box = Self.checkboxRange(in: text) else { return false }
        let hit = NSRange(location: r.location + box.location, length: box.length)
        guard NSLocationInRange(index, hit) || index == NSMaxRange(hit) else { return false }
        let checked = (text as NSString).substring(with: box).lowercased() == "[x]"
        let mark = NSRange(location: hit.location + 1, length: 1)
        return replaceLine(mark, with: checked ? " " : "x", actionName: checked ? "Uncheck Item" : "Check Item")
    }

    /// Replaces a range as its own undo step, keeping the caret where it was relative to the text.
    @discardableResult
    func replaceLine(_ range: NSRange, with new: String, actionName: String) -> Bool {
        let sel = textView.selectedRange()
        startOwnUndoStep()
        guard textView.shouldChangeText(in: range, replacementString: new) else { return false }
        textView.textStorage?.replaceCharacters(in: range, with: NSAttributedString(string: new, attributes: highlighter.baseAttributes))
        textView.didChangeText()
        let delta = (new as NSString).length - range.length
        let loc = sel.location > NSMaxRange(range) ? sel.location + delta : min(sel.location, range.location + (new as NSString).length)
        textView.setSelectedRange(NSRange(location: max(0, loc), length: sel.length))
        textView.undoManager?.setActionName(actionName)
        return true
    }

    /// Ends the undo group of earlier edits in the same event, so the next edit is its own undo step.
    func startOwnUndoStep() {
        if let um = textView.undoManager, um.groupsByEvent, um.groupingLevel == 1 { um.endUndoGrouping(); um.beginUndoGrouping() }
    }
}
