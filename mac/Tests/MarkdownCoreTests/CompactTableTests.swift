import Testing
import Foundation
@testable import MarkdownCore

@Suite struct CompactTableTests {
    let source = "| Question | Response |\n| :-- | --: |\n| A very long question that would make the aligned table too wide | yes |\n| Short | |"

    @Test func compactWhenWiderThanTheEditor() throws {
        var t = try #require(MarkdownTable.parse(source))
        #expect(t.alignedWidth > 40)
        t.layoutWidth = 40
        #expect(t.isCompact)
        #expect(t.formatted() == "| Question | Response |\n| :-- | --: |\n| A very long question that would make the aligned table too wide | yes |\n| Short |  |")
        t.layoutWidth = 200
        #expect(!t.isCompact && t.formatted().contains("| Short                                                           |          |"))
        t.layoutWidth = nil
        #expect(!t.isCompact)
    }

    @Test func caretPositionsFollowTheCompactLayout() throws {
        var t = try #require(MarkdownTable.parse(source))
        t.layoutWidth = 40
        let text = t.formatted() as NSString
        for (row, col, expected) in [(0, 1, "Response"), (1, 0, "A very long question that would make the aligned table too wide"), (1, 1, "yes"), (2, 0, "Short")] {
            let r = TableEditor.cellRange(in: t, row: row, column: col)
            #expect(text.substring(with: r) == expected, "row \(row) col \(col)")
        }
        let empty = TableEditor.cellRange(in: t, row: 2, column: 1)
        #expect(empty.length == 0 && text.substring(with: NSRange(location: empty.location - 2, length: 2)) == "| ")
    }

    @Test func commandsKeepTheCompactLayout() throws {
        let loc = try #require(TableEditor.locate(in: source, caret: 3)).withLayoutWidth(40)
        let edit = try #require(TableEditor.apply(.insertRowBelow, at: loc))
        #expect(edit.replacement.contains("| Question | Response |\n| :-- | --: |\n|  |  |\n| A very long"), "\(edit.replacement)")
    }
}
