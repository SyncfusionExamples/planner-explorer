// SPDX-License-Identifier: Apache-2.0
import XCTest
import AppKit

/// UI tests (spec 10.3). Each test copies a fixture repo to a temporary folder and launches the app with
/// `--ui-test --repo <copy>` and the scripted AI (`PLANNER_EXPLORER_AI_MOCK`), so no key or network is needed.
final class PlannerExplorerUITests: XCTestCase {
    var app: XCUIApplication!
    var repo: URL!
    /// The test's temporary folder: the repo copy, the AI request log and the app's config folder.
    var tmp: URL!

    override func setUp() {
        continueAfterFailure = false
    }

    override func tearDown() {
        app?.terminate()
        if let repo { try? FileManager.default.removeItem(at: repo.deletingLastPathComponent()) }
    }

    // MARK: Helpers

    private var fixtures: URL {
        Bundle(for: Self.self).url(forResource: "UITestFixtures", withExtension: nil)!
    }

    /// Copies a fixture repo, restores its dot files and adds `.git`, then launches the app on it.
    private func launch(_ fixture: String, env: [String: String] = [:]) {
        let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("pe-uitest-\(UUID().uuidString)")
        let dest = tmp.appendingPathComponent("repo")
        try! FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
        try! FileManager.default.copyItem(at: fixtures.appendingPathComponent(fixture), to: dest)
        Self.restoreDotFiles(dest)
        try! FileManager.default.createDirectory(at: dest.appendingPathComponent(".git"), withIntermediateDirectories: true)
        repo = dest
        self.tmp = tmp
        let config = tmp.appendingPathComponent("config")
        try! FileManager.default.createDirectory(at: config, withIntermediateDirectories: true)
        app = XCUIApplication()
        app.launchArguments = ["--ui-test", "--repo", dest.path]
        app.launchEnvironment["PLANNER_EXPLORER_CONFIG_DIR"] = config.path
        app.launchEnvironment["PLANNER_EXPLORER_AI_MOCK"] = fixtures.appendingPathComponent("mock-ai.json").path
        app.launchEnvironment["PLANNER_EXPLORER_AI_MOCK_LOG"] = tmp.appendingPathComponent("requests.jsonl").path
        app.launchEnvironment["PLANNER_TODAY"] = "2026-11-27"
        for (k, v) in env { app.launchEnvironment[k] = v }
        app.launch()
        XCTAssertTrue(app.windows.firstMatch.waitForExistence(timeout: 15))
    }

    /// Quits and starts the app again on the same repo and config, keeping its preferences.
    private func relaunch() {
        app.terminate()
        if !app.launchArguments.contains("--keep-defaults") { app.launchArguments.append("--keep-defaults") }
        app.launch()
        XCTAssertTrue(app.windows.firstMatch.waitForExistence(timeout: 15))
    }

    /// Writes an AI script for this test and returns the launch environment that uses it.
    private func mockScript(_ json: String) -> [String: String] {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("pe-mock-\(UUID().uuidString).json")
        try! json.write(to: url, atomically: true, encoding: .utf8)
        return ["PLANNER_EXPLORER_AI_MOCK": url.path]
    }

    /// The assistant panel header's text (a static text exposes it as its value).
    private var header: String { (element("modelHeader").value as? String) ?? element("modelHeader").label }

    /// The first element showing `s` as its label or value (SwiftUI text exposes its string as the value).
    private func text(_ s: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label == %@ OR value == %@", s, s)).firstMatch
    }

    private var requests: String { (try? String(contentsOf: tmp.appendingPathComponent("requests.jsonl"), encoding: .utf8)) ?? "" }
    private var configText: String { (try? String(contentsOf: tmp.appendingPathComponent("config/config.toml"), encoding: .utf8)) ?? "" }

    private func showAssistant() {
        if !element("composer").exists { app.typeKey("l", modifierFlags: [.command, .shift]) }
        XCTAssertTrue(element("composer").waitForExistence(timeout: 5), "composer")
    }

    /// Settings › AI.
    private func openAISettings() {
        app.typeKey(",", modifierFlags: .command)
        let ai = app.tabs["AI"].firstMatch
        XCTAssertTrue(ai.waitForExistence(timeout: 5), "Settings › AI")
        ai.click()
    }

    private func closeSettings() {
        app.typeKey("w", modifierFlags: .command)
    }

    private static func restoreDotFiles(_ dir: URL) {
        let fm = FileManager.default
        guard let e = fm.enumerator(at: dir, includingPropertiesForKeys: nil) else { return }
        let all = (e.allObjects as? [URL] ?? []).sorted { $0.path.count > $1.path.count }
        for u in all where u.lastPathComponent.hasPrefix("dot-") {
            let to = u.deletingLastPathComponent().appendingPathComponent("." + u.lastPathComponent.dropFirst(4))
            try? fm.moveItem(at: u, to: to)
        }
    }

    private func exists(_ rel: String) -> Bool { FileManager.default.fileExists(atPath: repo.appendingPathComponent(rel).path) }

    private func file(_ rel: String) -> String? { try? String(contentsOf: repo.appendingPathComponent(rel), encoding: .utf8) }

    private func waitFor(_ timeout: TimeInterval = 10, _ what: String, _ cond: () -> Bool) {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            if cond() { return }
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
        }
        XCTFail("Timed out waiting for: \(what)")
    }

    private func element(_ id: String) -> XCUIElement { app.descendants(matching: .any)[id].firstMatch }

    private func tap(_ id: String, timeout: TimeInterval = 10) {
        let e = element(id)
        XCTAssertTrue(e.waitForExistence(timeout: timeout), "\(id) not found")
        e.click()
    }

    private func dirs(in rel: String) -> [String] {
        (try? FileManager.default.contentsOfDirectory(atPath: repo.appendingPathComponent(rel).path))?.filter { !$0.hasPrefix(".") && $0 != "AGENTS.md" && $0 != "CLAUDE.md" } ?? []
    }

    private func chooseViewMenu(_ title: String) {
        app.menuBars.menuBarItems["View"].click()
        app.menuBars.menuItems[title].click()
    }

    /// The window's own button with this label. `app.buttons` also matches Touch Bar buttons, which can't be clicked.
    private func windowButton(_ label: String) -> XCUIElement {
        app.windows.descendants(matching: .button).matching(NSPredicate(format: "label == %@", label)).firstMatch
    }

    /// File › New Feature/Bug/Task, type a title, Create.
    private func newItem(_ menuTitle: String, _ title: String) {
        app.menuBars.menuBarItems["File"].click()
        app.menuBars.menuItems[menuTitle].click()
        let field = app.textFields["newItemTitle"].firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.click()
        field.typeText(title)
        app.buttons["Create"].firstMatch.click()
    }

    private func openItem(_ id: String) {
        tap("item:\(id)")
        waitFor(5, "\(id) opens") { app.windows.firstMatch.title.contains(id) || element("documentTabs").exists }
    }

    // MARK: Scenarios

    func testSetUp() {
        launch("empty")
        let setUp = app.buttons["Set Up"].firstMatch
        if setUp.waitForExistence(timeout: 5) { setUp.click() } else { app.buttons["Set Up Repo (spec.md and plans)"].firstMatch.click() }
        waitFor(10, "spec.md and .plans") { file("spec.md") != nil }
        for t in ["features", "bugs", "tasks"] {
            for f in ["AGENTS.md", "CLAUDE.md", ".planner.toml"] {
                XCTAssertNotNil(file(".plans/\(t)/\(f)"), ".plans/\(t)/\(f)")
            }
        }
        XCTAssertTrue(file("spec.md")!.contains("## Milestones"))
    }

    func testNewItemsIgnoreUnrelatedSelection() {
        launch("seeded")
        // A legacy bugs folder elsewhere is selected: new items still go to .plans/<type>.
        tap("folder:docs/bugs")
        newItem("New Bug…", "Crash on save")
        waitFor(10, "bug in .plans/bugs") { dirs(in: ".plans/bugs").contains { $0.hasSuffix("crash-on-save") } }
        XCTAssertTrue(dirs(in: "docs/bugs") == ["old-bug.md"], "nothing new in docs/bugs")
        // The bugs folder is selected: a feature still goes to .plans/features, a task to .plans/tasks.
        tap("folder:.plans/bugs")
        newItem("New Feature…", "Export to PDF")
        waitFor(10, "feature in .plans/features") { dirs(in: ".plans/features").contains { $0.hasSuffix("export-to-pdf") } }
        newItem("New Task…", "Upgrade dependencies")
        waitFor(10, "task in .plans/tasks") { dirs(in: ".plans/tasks").contains { $0.hasSuffix("upgrade-dependencies") } }
    }

    func testApprove() {
        launch("seeded")
        tap("folder:.plans/features")
        openItem("FEAT-0001")
        app.typeKey("a", modifierFlags: [.command, .option])
        waitFor(10, "approved: yes") { file(".plans/features/FEAT-0001-login/README.md")?.contains("approved: yes") == true }
        XCTAssertTrue(file(".plans/features/FEAT-0001-login/README.md")!.contains("approved-on: "))
        app.typeKey("a", modifierFlags: [.command, .option])
        waitFor(10, "approval revoked") { file(".plans/features/FEAT-0001-login/README.md")?.contains("approved: no") == true }
        XCTAssertFalse(file(".plans/features/FEAT-0001-login/README.md")!.contains("approved-on"))
    }

    func testHideDone() {
        launch("seeded")
        tap("folder:.plans/features")
        XCTAssertTrue(element("item:FEAT-0002").waitForExistence(timeout: 5))
        // The menu item, not ⌥⌘D: macOS uses that shortcut for hiding the Dock.
        chooseViewMenu("Hide Done Items")
        waitFor(5, "done item hidden") { !element("item:FEAT-0002").exists }
        XCTAssertTrue(element("item:FEAT-0001").exists)
        chooseViewMenu("Hide Done Items")
        waitFor(5, "done item shown again") { element("item:FEAT-0002").exists }
    }

    func testSourceSplitPreviewRendersMermaid() {
        launch("seeded")
        tap("spec:spec.md")
        app.typeKey("/", modifierFlags: [.command])            // Preview
        waitFor(15, "Mermaid rendered as SVG") { element("diagramCount").exists }
        let count = element("diagramCount")
        XCTAssertEqual((count.value as? String) ?? count.label, "1 diagram")
        app.typeKey("/", modifierFlags: [.command])            // back to Source
        app.typeKey("/", modifierFlags: [.command, .control])  // Split
        waitFor(15, "Split shows the preview") { element("diagramCount").exists }
    }

    func testSpecAttachmentsTab() {
        launch("seeded", env: ["PLANNER_EXPLORER_UITEST_PICK": fixtures.appendingPathComponent("notes.txt").path])
        tap("spec:spec.md")
        let tabs = element("documentTabs")
        XCTAssertTrue(tabs.waitForExistence(timeout: 5))
        tabs.radioButtons["Attachments"].firstMatch.click()
        tap("addAttachment")
        waitFor(10, "spec-assets/attachments/notes.txt") { file("spec-assets/attachments/notes.txt") != nil }
        XCTAssertTrue(file("spec-assets/attachments.yaml")?.contains("file: attachments/notes.txt") == true)
    }

    func testItemAndAttachmentsTabsSwitchBothWays() {
        launch("seeded")
        tap("folder:.plans/features")
        openItem("FEAT-0001")
        let tabs = element("documentTabs")
        XCTAssertTrue(tabs.waitForExistence(timeout: 5))
        XCTAssertFalse(element("addAttachment").exists, "Attachments shows before it is picked")
        for _ in 0..<2 {
            tabs.radioButtons["Attachments"].firstMatch.click()
            waitFor(5, "Attachments tab shows") { element("addAttachment").exists }
            tabs.radioButtons["Item"].firstMatch.click()
            waitFor(5, "Item tab shows") { !element("addAttachment").exists }
        }
    }

    func testPasteImage() {
        launch("seeded")
        tap("folder:.plans/features")
        openItem("FEAT-0001")
        let pb = NSPasteboard.general
        pb.clearContents()
        let image = NSImage(size: NSSize(width: 8, height: 8))
        image.lockFocus(); NSColor.systemTeal.setFill(); NSRect(x: 0, y: 0, width: 8, height: 8).fill(); image.unlockFocus()
        let png = NSBitmapImageRep(data: image.tiffRepresentation!)!.representation(using: .png, properties: [:])!
        pb.setData(png, forType: .png)
        let editor = app.textViews.firstMatch
        XCTAssertTrue(editor.waitForExistence(timeout: 5))
        editor.click()
        app.typeKey("v", modifierFlags: .command)
        waitFor(10, "images/pasted-*.png") { dirs(in: ".plans/features/FEAT-0001-login/images").contains { $0.hasPrefix("pasted-") && $0.hasSuffix(".png") } }
    }

    func testMockAIRunWithHunkReview() {
        launch("seeded")
        tap("folder:.plans/features")
        openItem("FEAT-0001")
        app.typeKey("i", modifierFlags: [.command, .option])   // Complete with AI
        let answer = element("answerQuestions")
        XCTAssertTrue(answer.waitForExistence(timeout: 15), "question card")
        app.radioButtons["Email and password"].firstMatch.click()
        answer.click()
        tap("reject:1", timeout: 15)
        tap("applyReview")
        let path = ".plans/features/FEAT-0001-login/README.md"
        waitFor(10, "accepted hunk written") { file(path)?.contains("UI test summary") == true }
        XCTAssertFalse(file(path)!.contains("UI test log line"), "the rejected hunk was written")
        XCTAssertTrue(file(path)!.contains("approved: no"))
        XCTAssertTrue(header.hasPrefix("Auto · openai/gpt-6.1-sol"), header)
    }

    // MARK: BUG-hearty-dolphin-E89H: the review dialog

    private let loginPath = ".plans/features/FEAT-0001-login/README.md"

    /// A run that proposes three separate hunks to FEAT-0001 (priority, summary, scope), then asks a question,
    /// so the test can act while the run waits.
    private func threeHunkScript() -> [String: String] {
        mockScript(#"""
        {"models": {"data": [{"id": "anthropic/claude-sonnet-5.5", "name": "Claude Sonnet 5.5", "created": 300, "pricing": {"prompt": "0.000003", "completion": "0.000015"}}]},
         "responses": [
          {"tool_calls": [
            {"name": "edit_file", "arguments": {"path": ".plans/features/FEAT-0001-login/README.md", "old": "priority: medium", "new": "priority: high"}},
            {"name": "edit_file", "arguments": {"path": ".plans/features/FEAT-0001-login/README.md", "old": "<!-- One or two sentences: what this feature does and who it is for. -->", "new": "Hunk B summary."}},
            {"name": "edit_file", "arguments": {"path": ".plans/features/FEAT-0001-login/README.md", "old": "## Out of scope\n", "new": "## Out of scope\n\nHunk C scope.\n"}},
            {"name": "ask_user", "arguments": {"questions": [{"question": "Go on?", "options": ["Yes", "No"]}]}}
          ]},
          {"text": "Proposed three changes."}
         ]}
        """#)
    }

    /// Runs Complete with AI on FEAT-0001 with the three-hunk script. `whileWaiting` runs while the question
    /// card is shown; the review is open when this returns.
    private func openThreeHunkReview(whileWaiting: () -> Void = {}) {
        launch("seeded", env: threeHunkScript())
        tap("folder:.plans/features")
        openItem("FEAT-0001")
        app.typeKey("i", modifierFlags: [.command, .option])   // Complete with AI
        let answer = element("answerQuestions")
        XCTAssertTrue(answer.waitForExistence(timeout: 15), "question card")
        whileWaiting()
        app.radioButtons["Yes"].firstMatch.click()
        answer.click()
        XCTAssertTrue(element("applyReview").waitForExistence(timeout: 15), "review")
    }

    private var reviewCount: String { (element("reviewCount").value as? String) ?? element("reviewCount").label }

    func testReviewAcceptOneHunk() {
        openThreeHunkReview()
        XCTAssertEqual(reviewCount, "3 of 3 changes accepted")
        tap("rejectAll")
        tap("accept:2")
        XCTAssertEqual(reviewCount, "1 of 3 changes accepted")
        tap("applyReview")
        waitFor(10, "hunk C written") { file(loginPath)?.contains("Hunk C scope.") == true }
        XCTAssertTrue(file(loginPath)!.contains("priority: medium"), "hunk A was written")
        XCTAssertFalse(file(loginPath)!.contains("Hunk B summary."), "hunk B was written")
    }

    func testReviewRejectAllWritesNothing() {
        openThreeHunkReview()
        let before = file(loginPath)
        tap("rejectAll")
        XCTAssertEqual(reviewCount, "0 of 3 changes accepted")
        tap("applyReview")
        waitFor(5, "review closed") { !element("applyReview").exists }
        XCTAssertEqual(file(loginPath), before)
    }

    func testReviewToggleAndAcceptAll() {
        openThreeHunkReview()
        tap("rejectAll")
        tap("acceptAll")
        tap("reject:0")
        tap("accept:0")
        tap("reject:0")
        XCTAssertEqual(reviewCount, "2 of 3 changes accepted")
        tap("applyReview")
        waitFor(10, "written") { file(loginPath)?.contains("Hunk C scope.") == true }
        XCTAssertTrue(file(loginPath)!.contains("Hunk B summary."))
        XCTAssertTrue(file(loginPath)!.contains("priority: medium"))
    }

    func testReviewEscAsksBeforeDiscarding() {
        openThreeHunkReview()
        let before = file(loginPath)
        tap("reject:1")
        app.typeKey(.escape, modifierFlags: [])
        XCTAssertTrue(text("Discard all proposed changes?").waitForExistence(timeout: 5), "confirmation")
        windowButton("Cancel").click()
        waitFor(5, "confirmation closed") { !text("Discard all proposed changes?").exists }
        XCTAssertTrue(element("applyReview").exists, "the review closed on Cancel")
        XCTAssertEqual(reviewCount, "2 of 3 changes accepted", "Cancel lost the decisions")
        app.typeKey(.escape, modifierFlags: [])
        XCTAssertTrue(text("Discard all proposed changes?").waitForExistence(timeout: 5), "confirmation")
        // The alert's Discard, not the sheet's own Discard button behind it.
        app.windows.descendants(matching: .button).matching(NSPredicate(format: "label == 'Discard' AND identifier != 'discardReview'")).firstMatch.click()
        waitFor(5, "review closed") { !element("applyReview").exists }
        XCTAssertEqual(file(loginPath), before)
    }

    func testReviewHunksOfAFileChangedOnDiskCantBeAccepted() {
        openThreeHunkReview(whileWaiting: {
            let url = repo.appendingPathComponent(loginPath)
            let text = try! String(contentsOf: url, encoding: .utf8)
            try! (text + "\nEdited elsewhere.\n").write(to: url, atomically: true, encoding: .utf8)
        })
        XCTAssertEqual(reviewCount, "0 of 3 changes accepted")
        XCTAssertFalse(element("accept:0").isEnabled, "accept:0 is enabled")
        tap("acceptAll")
        XCTAssertEqual(reviewCount, "0 of 3 changes accepted", "Accept All accepted a conflicting hunk")
        XCTAssertTrue(app.buttons["Run Again"].firstMatch.exists)
    }

    func testWebToggle() {
        launch("seeded")
        showAssistant()
        let toggle = element("webToggle")
        XCTAssertTrue(toggle.waitForExistence(timeout: 5))
        XCTAssertEqual(toggle.value as? String, "on")
        toggle.click()
        waitFor(5, "web off") { (toggle.value as? String) == "off" }
        toggle.click()
        waitFor(5, "web on") { (toggle.value as? String) == "on" }
    }

    // MARK: FEAT-sunny-swan-RE5T: composer height and keys

    func testComposerSplitterResizesAndIsRemembered() {
        launch("seeded")
        showAssistant()
        let composer = element("composer")
        XCTAssertEqual(composer.frame.height, 120, accuracy: 2)
        let splitter = element("composerSplitter")
        XCTAssertTrue(splitter.exists)
        // XCUITest's press-and-drag doesn't reach this AppKit view (clicks and keys do), so the 80 pt change is
        // made with the splitter's own keyboard steps: focus it and press Up eight times (10 pt each).
        splitter.click()
        for _ in 0..<8 { app.typeKey(.upArrow, modifierFlags: []) }
        waitFor(5, "composer 200 pt") { abs(composer.frame.height - 200) <= 2 }
        relaunch()
        showAssistant()
        XCTAssertEqual(element("composer").frame.height, 200, accuracy: 2)
        element("composerSplitter").doubleClick()
        waitFor(5, "composer back to 120 pt") { abs(element("composer").frame.height - 120) <= 2 }
    }

    func testShiftReturnInsertsNewlineAndReturnSends() {
        launch("seeded")
        showAssistant()
        let composer = element("composer")
        composer.click()
        composer.typeText("a")
        composer.typeKey(.return, modifierFlags: .shift)
        composer.typeText("b")
        XCTAssertEqual(composer.value as? String, "a\nb")
        XCTAssertFalse(requests.contains("a\\nb"), "sent before Return")
        composer.typeKey(.return, modifierFlags: [])
        waitFor(10, "the two-line message is sent") { requests.contains("a\\nb") }
    }

    func testCommandReturnSends() {
        launch("seeded")
        showAssistant()
        let composer = element("composer")
        composer.click()
        composer.typeText("command return")
        composer.typeKey(.return, modifierFlags: .command)
        waitFor(10, "sent with ⌘Return") { requests.contains("command return") }
    }

    // MARK: FEAT-fair-clover-UR5X: attach strip, Expand Spec, composer, quick actions

    func testAttachPDFFromTheStrip() {
        launch("seeded", env: ["PLANNER_EXPLORER_UITEST_PICK": fixtures.appendingPathComponent("sample.pdf").path])
        tap("folder:.plans/features")
        openItem("FEAT-0001")
        tap("attachPDF")
        let readme = ".plans/features/FEAT-0001-login/README.md"
        waitFor(10, "attachments/sample.pdf") { exists(".plans/features/FEAT-0001-login/attachments/sample.pdf") }
        waitFor(5, "link inserted and saved") { file(readme)?.contains("[sample.pdf](attachments/sample.pdf)") == true }
        XCTAssertTrue(file(readme)!.contains("kind: pdf"), "front matter doesn't list the PDF")
        element("documentTabs").radioButtons["Attachments"].firstMatch.click()
        let shown = element("attachmentsTable").staticTexts["sample.pdf"].firstMatch
        XCTAssertTrue(shown.waitForExistence(timeout: 5), "Attachments tab doesn't show the file")
    }

    func testAttachImageFromTheStrip() {
        launch("seeded", env: ["PLANNER_EXPLORER_UITEST_PICK": fixtures.appendingPathComponent("sample.png").path])
        tap("folder:.plans/features")
        openItem("FEAT-0001")
        tap("attachImage")
        let readme = ".plans/features/FEAT-0001-login/README.md"
        waitFor(10, "images/sample.png") { exists(".plans/features/FEAT-0001-login/images/sample.png") }
        waitFor(5, "inline image inserted") { file(readme)?.contains("![sample.png](images/sample.png)") == true }
        XCTAssertTrue(file(readme)!.hasPrefix("---\n"), "the link went into or before the front matter")
        XCTAssertTrue(file(readme)!.contains("kind: image"))
    }

    func testAttachZipToTheSpec() {
        launch("seeded", env: ["PLANNER_EXPLORER_UITEST_PICK": fixtures.appendingPathComponent("sample.zip").path])
        tap("spec:spec.md")
        tap("attachZip")
        waitFor(10, "spec-assets/attachments/sample.zip") { exists("spec-assets/attachments/sample.zip") }
        XCTAssertTrue(file("spec-assets/attachments.yaml")?.contains("sample.zip") == true)
        waitFor(5, "link under ## Attachments") { file("spec.md")?.contains("sample.zip](spec-assets/attachments/sample.zip)") == true }
    }

    // MARK: FEAT-royal-cougar-M8RU: Attach Markdown

    func testAttachMarkdownFromTheStrip() {
        let pick = ["sample.md", "sample.html"].map { fixtures.appendingPathComponent($0).path }.joined(separator: "\n")
        launch("seeded", env: ["PLANNER_EXPLORER_UITEST_PICK": pick])
        tap("folder:.plans/features")
        openItem("FEAT-0001")
        let button = element("attachMarkdown")
        XCTAssertTrue(button.waitForExistence(timeout: 5))
        button.click()
        let dir = ".plans/features/FEAT-0001-login"
        waitFor(10, "both files in attachments/") { exists("\(dir)/attachments/sample.md") && exists("\(dir)/attachments/sample.html") }
        waitFor(5, "links inserted and saved") {
            let t = file("\(dir)/README.md") ?? ""
            return t.contains("[sample.md](attachments/sample.md)") && t.contains("[sample.html](attachments/sample.html)")
        }
        let readme = file("\(dir)/README.md")!
        XCTAssertTrue(readme.range(of: #"file: attachments/sample\.md\s+kind: markdown"#, options: .regularExpression) != nil, "sample.md isn't kind: markdown")
        XCTAssertTrue(readme.range(of: #"file: attachments/sample\.html\s+kind: text"#, options: .regularExpression) != nil, "sample.html isn't kind: text")
    }

    func testAllAttachButtonsFitAtTheMinimumWidth() {
        launch("seeded", env: ["PLANNER_EXPLORER_UITEST_WINDOW": "1x1"])
        tap("folder:.plans/features")
        openItem("FEAT-0001")
        showAssistant()  // the narrowest editor: the assistant panel takes its share too
        let window = app.windows.firstMatch
        // Asked for 1×1, the window stops at its effective minimum (the panes' own minimums, wider than 640 pt).
        XCTAssertLessThan(window.frame.width, 1000, "the window didn't shrink to its minimum")
        for id in ["attachImage", "attachZip", "attachOffice", "attachPDF", "attachMarkdown", "attachLog", "expandSpec"] {
            let e = element(id)
            XCTAssertTrue(e.waitForExistence(timeout: 5), "\(id) missing")
            XCTAssertTrue(e.isHittable, "\(id) isn't hittable at width \(window.frame.width)")
        }
        XCTAssertLessThanOrEqual(element("attachLog").frame.maxX, element("expandSpec").frame.minX, "Expand Spec overlaps Attach Log")
        XCTAssertLessThanOrEqual(element("expandSpec").frame.maxX, window.frame.maxX, "Expand Spec is past the window edge")
    }

    func testComposerIsForCustomInstructionsAndQuickActionsSitAboveTheList() {
        launch("seeded")
        showAssistant()
        XCTAssertFalse(element("attachToConversation").exists, "the composer still has a paperclip")
        XCTAssertTrue(element("customInstructionsCaption").exists)
        let quick = element("quick:complete")
        let filter = element("filterItems")
        XCTAssertTrue(quick.waitForExistence(timeout: 5) && filter.exists)
        XCTAssertLessThan(quick.frame.maxY, filter.frame.minY, "quick actions aren't above the filter field")
        XCTAssertLessThan(quick.frame.maxX, element("composer").frame.minX, "quick actions are in the assistant panel")
    }

    func testExpandSpecSendsTheCustomInstruction() {
        launch("seeded", env: mockScript(#"""
        {"models": {"data": [{"id": "anthropic/claude-sonnet-5.5", "name": "Claude Sonnet 5.5", "created": 300, "pricing": {"prompt": "0.000003", "completion": "0.000015"}}]},
         "responses": [{"text": "Expanded."}]}
        """#))
        openAISettings()
        let editor = element("expandInstruction")
        XCTAssertTrue(editor.waitForExistence(timeout: 5))
        editor.click()
        editor.typeKey("a", modifierFlags: .command)
        editor.typeText("Custom expand words.")
        waitFor(5, "instruction saved") { configText.contains("Custom expand words.") }
        closeSettings()
        tap("folder:.plans/features")
        openItem("FEAT-0001")
        tap("expandSpec")
        waitFor(10, "request sent") { requests.contains("Custom expand words.") }
        XCTAssertTrue(text("Custom expand words.").waitForExistence(timeout: 5), "transcript doesn't start with the instruction")
    }

    // MARK: BUG-kind-narwhal-3X5U: choosing and switching models

    func testChooseAModelStaysSelectedAndPicksWithTheKeyboard() {
        launch("seeded")
        openAISettings()
        let picked = app.radioButtons["Choose a model"].firstMatch
        XCTAssertTrue(picked.waitForExistence(timeout: 5))
        picked.click()
        XCTAssertEqual(picked.value as? Int, 1, "the radio button jumped back to Auto")
        let list = element("modelList")
        XCTAssertTrue(list.waitForExistence(timeout: 10), "the list didn't load")
        let first = list.cells.firstMatch
        XCTAssertTrue(first.waitForExistence(timeout: 5))
        first.click()
        app.typeKey(.downArrow, modifierFlags: [])
        // Sorted by name: Claude Opus 5.5, Claude Sonnet 5.5, … → the arrow picks Sonnet.
        waitFor(5, "config.toml has the picked model") { configText.contains("model = \"anthropic/claude-sonnet-5.5\"") }
        XCTAssertEqual(element("selectedModel").value as? String, "anthropic/claude-sonnet-5.5")
        XCTAssertEqual(picked.value as? Int, 1)
    }

    func testModelListErrorOffersTryAgain() {
        launch("seeded", env: mockScript(#"{"responses": []}"#))
        openAISettings()
        app.radioButtons["Choose a model"].firstMatch.click()
        XCTAssertTrue(element("modelError").waitForExistence(timeout: 10), "no error under the list")
        XCTAssertTrue(element("retryModels").exists, "no Try Again button")
    }

    func testSwitchingModelsKeepsTheConversation() {
        launch("seeded", env: mockScript(#"""
        {"models": {"data": [
          {"id": "anthropic/claude-sonnet-5.5", "name": "Claude Sonnet 5.5", "created": 300, "pricing": {"prompt": "0.000003", "completion": "0.000015"}},
          {"id": "anthropic/claude-opus-5.5", "name": "Claude Opus 5.5", "created": 320, "pricing": {"prompt": "0.000005", "completion": "0.000025"}}
        ]}, "responses": [{"text": "First reply.", "cost": 0.5}, {"text": "Second reply.", "cost": 0.25}]}
        """#))
        showAssistant()
        let composer = element("composer")
        composer.click()
        composer.typeText("hello\n")
        XCTAssertTrue(text("First reply.").waitForExistence(timeout: 10))
        XCTAssertTrue(header.hasPrefix("Auto · anthropic/claude-sonnet-5.5"), header)
        openAISettings()
        app.radioButtons["Choose a model"].firstMatch.click()
        let opus = text("anthropic/claude-opus-5.5")
        XCTAssertTrue(opus.waitForExistence(timeout: 10))
        opus.click()
        closeSettings()
        waitFor(10, "header shows the new model") { header.hasPrefix("anthropic/claude-opus-5.5") }
        XCTAssertTrue(text("Switched to anthropic/claude-opus-5.5.").waitForExistence(timeout: 5))
        composer.click()
        composer.typeText("again\n")
        XCTAssertTrue(text("Second reply.").waitForExistence(timeout: 10))
        XCTAssertTrue(text("First reply.").exists, "the transcript lost the first reply")
        XCTAssertEqual(element("assistantCost").value as? String, "$0.7500")
        XCTAssertTrue(requests.contains("\"model\":\"anthropic/claude-opus-5.5\""))
    }
}
