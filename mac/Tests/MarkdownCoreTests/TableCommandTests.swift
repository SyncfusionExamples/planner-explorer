import Foundation
import Testing
@testable import MarkdownCore

/// Acceptance tests from the table editing spec (section 9).
/// `‸` marks the caret; `⟦…⟧` marks a selection in the expected output.
@Suite struct TableCommandTests {
    /// Removes the caret marker and returns the text and caret offset (UTF-16).
    static func split(_ marked: String) -> (String, Int) {
        let ns = marked as NSString
        let caret = ns.range(of: "‸").location
        return (ns.replacingCharacters(in: NSRange(location: caret, length: 1), with: ""), caret)
    }

    /// Applies a command and renders the result with `‸` or `⟦…⟧` markers, or nil.
    static func run(_ command: TableCommand, _ marked: String) -> String? {
        let (text, caret) = split(marked)
        guard let edit = TableEditor.apply(command, to: text, selection: NSRange(location: caret, length: 0)) else { return nil }
        var result = (text as NSString).replacingCharacters(in: edit.range, with: edit.replacement) as NSString
        let sel = edit.selection
        if sel.length > 0 {
            result = result.replacingCharacters(in: NSRange(location: NSMaxRange(sel), length: 0), with: "⟧") as NSString
            result = result.replacingCharacters(in: NSRange(location: sel.location, length: 0), with: "⟦") as NSString
        } else {
            result = result.replacingCharacters(in: NSRange(location: sel.location, length: 0), with: "‸") as NSString
        }
        return result as String
    }

    // 9.1 Format
    @Test func format() {
        #expect(Self.run(.format, "Intro\n\n|Name|Role|\n|-|:-:|\n|Ada‸|Engineer|\n|Grace Hopper|Admiral|\n\nAfter")
                == "Intro\n\n| Name         |   Role   |\n| ------------ | :------: |\n| Ada‸          | Engineer |\n| Grace Hopper | Admiral  |\n\nAfter")
        #expect(Self.run(.format, "a ‸| b\n--|--\n1|2") == "| a‸   | b   |\n| --- | --- |\n| 1   | 2   |")
        #expect(Self.run(.format, "  | 名前 | x |\n  |---|---:|\n  | 🙂 | 12‸ |")
                == "  | 名前 |   x |\n  | ---- | --: |\n  | 🙂   |  12‸ |")
        #expect(Self.run(.format, "| a | b |\n|---|---|\n| short‸ |") == "| a     | b   |\n| ----- | --- |\n| short‸ |     |")
    }

    @Test func delimiterParsing() {
        #expect(MarkdownTable.delimiterAlignments("| a | --- |") == nil)
        #expect(MarkdownTable.delimiterAlignments("|:--|--:|:-:|---|") == [.left, .right, .center, .none])
    }

    // 9.2 Detection
    @Test func detection() {
        #expect(Self.run(.format, "a ‸| b\nno delimiter") == nil)
        #expect(Self.run(.format, "```\n| a |\n|---|\n| 1‸ |\n```") == nil)
        #expect(Self.run(.format, "plain‸ text") == nil)
        #expect(Self.run(.format, "| x‸ |\n\n| a |\n|---|") == nil)
    }

    // 9.3 Rows
    static let rows = "| a | b |\n| --- | --- |\n| 1 | 2‸ |\n| 3 | 4 |"

    @Test func rowCommands() {
        #expect(Self.run(.insertRowAbove, Self.rows) == "| a   | b   |\n| --- | --- |\n|     | ‸    |\n| 1   | 2   |\n| 3   | 4   |")
        #expect(Self.run(.insertRowBelow, Self.rows) == "| a   | b   |\n| --- | --- |\n| 1   | 2   |\n|     | ‸    |\n| 3   | 4   |")
        #expect(Self.run(.deleteRow, Self.rows) == "| a   | b   |\n| --- | --- |\n| 3   | ‸4   |")
        #expect(Self.run(.moveRowDown, Self.rows) == "| a   | b   |\n| --- | --- |\n| 3   | 4   |\n| 1   | 2‸   |")
        #expect(Self.run(.moveRowUp, Self.rows) == "| 1   | 2‸   |\n| --- | --- |\n| a   | b   |\n| 3   | 4   |")
    }

    @Test func rowEdgeCases() {
        #expect(Self.run(.moveRowUp, "| a‸ | b |\n| --- | --- |\n| 1 | 2 |") == nil)
        #expect(Self.run(.deleteRow, "| a‸ | b |\n| --- | --- |") == nil)
        #expect(Self.run(.deleteRow, "| a | b |\n| -‸-- | --- |\n| 1 | 2 |") == nil)
        #expect(Self.run(.insertRowBelow, "| a |\n| ‸--- |") == "| a   |\n| --- |\n| ‸    |")
        // Deleting the header promotes the first body row.
        #expect(Self.run(.deleteRow, "| a‸ | b |\n| --- | --- |\n| 1 | 2 |") == "| ‸1   | 2   |\n| --- | --- |")
    }

    // 9.4 Columns
    static let columns = "| a | bee |\n|---|:--|\n| 1‸ | 2 |"

    @Test func columnCommands() {
        #expect(Self.run(.insertColumnLeft, Self.columns) == "|     | a   | bee |\n| --- | --- | :-- |\n| ‸    | 1   | 2   |")
        #expect(Self.run(.insertColumnRight, Self.columns) == "| a   |     | bee |\n| --- | --- | :-- |\n| 1   | ‸    | 2   |")
        #expect(Self.run(.deleteColumn, Self.columns) == "| bee |\n| :-- |\n| ‸2   |")
        #expect(Self.run(.moveColumnRight, Self.columns) == "| bee | a   |\n| :-- | --- |\n| 2   | 1‸   |")
        #expect(Self.run(.moveColumnLeft, Self.columns) == nil)
        #expect(Self.run(.align(.right), Self.columns) == "|   a | bee |\n| --: | :-- |\n|   1‸ | 2   |")
        #expect(Self.run(.align(.center), Self.columns) == "|  a  | bee |\n| :-: | :-- |\n|  1‸  | 2   |")
        #expect(Self.run(.deleteColumn, "| a |\n|---|\n| 1‸ |") == nil)
    }

    // 9.5 Tab navigation
    static let nav = "| a | b |\n|---|---|\n| one‸ | two |"

    @Test func navigation() {
        #expect(Self.run(.nextCell, Self.nav) == "| a   | b   |\n| --- | --- |\n| one | ⟦two⟧ |")
        #expect(Self.run(.previousCell, Self.nav) == "| a   | ⟦b⟧   |\n| --- | --- |\n| one | two |")
        #expect(Self.run(.nextCell, "| a | b |\n|---|---|\n| one | two‸ |") == "| a   | b   |\n| --- | --- |\n| one | two |\n| ‸    |     |")
        #expect(Self.run(.nextCell, "| a | b‸ |\n|---|---|") == "| a   | b   |\n| --- | --- |\n| ‸    |     |")
        #expect(Self.run(.previousCell, "| a‸ | b |\n|---|---|") == "| ⟦a⟧   | b   |\n| --- | --- |")
        #expect(Self.run(.nextCell, "plain‸") == nil)
        #expect(Self.run(.nextCell, "| a | b |\n|-‸--|---|\n| 1 | 2 |") == "| a   | b   |\n| --- | --- |\n| ⟦1⟧   | 2   |")
        #expect(Self.run(.previousCell, "| a | b |\n|-‸--|---|\n| 1 | 2 |") == "| a   | ⟦b⟧   |\n| --- | --- |\n| 1   | 2   |")
    }

    @Test func newTableAndConversion() {
        #expect(MarkdownTable.empty(rows: 1, columns: 2).formatted() == "| Column 1 | Column 2 |\n| -------- | -------- |\n|          |          |")
        let t = TableEditor.convert("Name\tNote\n\nAnn\ta|b\nBo\n")!
        #expect(t.header == ["Name", "Note"])
        #expect(t.rows == [["Ann", "a\\|b"], ["Bo", ""]])
        #expect(TableEditor.convert("x, y\n1,2")!.header == ["x", "y"])
    }

    @Test func titles() {
        #expect(TableCommand.insertRowAbove.sentenceTitle == "Insert row above")
        #expect(TableCommand.align(.none).title == "Remove Column Alignment")
    }
}
