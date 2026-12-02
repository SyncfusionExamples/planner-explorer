// SPDX-License-Identifier: Apache-2.0
import XCTest
@testable import Planner_Explorer_Debug

/// Unit tests of the Swift layer over the Rust core.
final class PlannerExplorerTests: XCTestCase {
    func testItemFilterTitlesAndRawValues() {
        XCTAssertEqual(ItemFilter.allCases.map(\.rawValue), ["all", "open", "done"])
        XCTAssertEqual(ItemFilter(rawValue: "open"), .open)
        XCTAssertEqual(ItemFilter.open.title, "Open Items (Hide Done)")
    }

    func testCoreSelftestPassesThroughTheBindings() {
        let steps = runSelftest(repo: nil)
        XCTAssertEqual(steps.count, 10)
        for s in steps { XCTAssertTrue(s.passed, "\(s.number) \(s.name): \(s.reason)") }
    }

    func testAttachmentConfirmationRule() {
        XCTAssertFalse(needsAttachmentConfirmation(fileName: "report.pdf"))
        XCTAssertTrue(needsAttachmentConfirmation(fileName: "tool.exe"))
    }

    /// FEAT-royal-cougar-M8RU: the Markdown button's types, Log narrowed, and every type has a known kind.
    func testAttachKindExtensions() {
        XCTAssertEqual(AttachKind.allCases, [.image, .zip, .office, .pdf, .markdown, .log])
        XCTAssertEqual(AttachKind.markdown.extensions, ["md", "markdown", "mdown", "html", "htm", "txt", "text"])
        for gone in ["md", "markdown", "mdown", "html", "htm"] {
            XCTAssertFalse(AttachKind.log.extensions.contains(gone), "Attach Log still offers .\(gone)")
        }
        XCTAssertEqual(AttachKind.log.extensions, ["log", "out", "err", "trace", "crash", "ips", "dmp", "stacktrace", "jsonl", "har", "txt", "text", "json", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf"])
        for k in AttachKind.allCases {
            for ext in k.extensions {
                XCTAssertNotEqual(attachmentKind(fileName: "f.\(ext)"), .other, "\(k.title): .\(ext) maps to other")
            }
        }
        XCTAssertEqual(attachmentKind(fileName: "a.md"), .markdown)
        XCTAssertEqual(attachmentKind(fileName: "a.html"), .text)
        // The tooltip (XCUITest can't read help text on macOS, so it is checked here).
        XCTAssertEqual(AttachKind.markdown.help(target: "attachments/ in FEAT-0001"),
                       "Attach Markdown: Markdown (.md, .markdown, .mdown), HTML (.html, .htm) and plain text (.txt, .text). Copied to attachments/ in FEAT-0001 so the assistant and coding agents can read them.")
        XCTAssertEqual(AttachKind.log.typesLabel, "logs, crash reports, JSON, YAML, XML and other text files")
    }
}
