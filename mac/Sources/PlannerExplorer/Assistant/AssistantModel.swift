// SPDX-License-Identifier: Apache-2.0
import AppKit
import Combine
import SwiftUI

/// Receives the core assistant's events (on its own threads) and hands them to the model on the main actor.
final class AssistantEventBridge: AssistantListener, @unchecked Sendable {
    weak var model: AssistantModel?
    func onEvent(event: AssistantEvent) {
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated { self?.model?.handle(event) }
        }
    }
}

/// One line in the assistant panel.
struct AssistantEntry: Identifiable, Equatable {
    enum Kind: Equatable { case user, assistant, tool, notice, error, questions }
    let id = UUID()
    var kind: Kind
    var text: String
    var questions: [AskQuestion] = []
    var requestID: UInt64 = 0
    var answered = false
    var error: AiErrorInfo?
}

extension Notification.Name {
    /// Posted by Settings › AI after it saved `config.toml`; the open conversations re-read the model and web access.
    static let aiSettingsChanged = Notification.Name("PlannerExplorer.aiSettingsChanged")
}

extension AskQuestion: @retroactive Identifiable {
    public var id: String { question }
}

/// The assistant panel's state: one conversation with the core `Assistant` (OpenRouter), its transcript, the
/// model header, cost, web access, clarifying questions and the review of proposed changes.
@MainActor
final class AssistantModel: ObservableObject {
    unowned let workspace: Workspace
    @Published private(set) var entries: [AssistantEntry] = []
    @Published private(set) var isRunning = false
    @Published private(set) var header: ModelHeader?
    /// What the header shows before a model is chosen: "Auto · chosen when you send" or the picked id.
    @Published private(set) var unchosenLabel = AssistantModel.unchosenLabel(loadAiSettings())
    @Published private(set) var cost: Double = 0
    @Published var webAccess: Bool
    @Published private(set) var keyStatus: KeyStatus = apiKeyStatus()
    @Published var review: Review?
    @Published var showReview = false
    @Published var draft = ""
    /// The action that produced the pending review, for "Run Again" after a conflict.
    private var lastAction: (() -> Void)?

    private var core: Assistant?
    private let bridge = AssistantEventBridge()
    private(set) var setupError: String?
    private var settingsObserver: NSObjectProtocol?

    init(workspace: Workspace) {
        self.workspace = workspace
        webAccess = loadAiSettings().webAccess
        bridge.model = self
        do {
            core = try Assistant(repoRoot: workspace.rootURL.path, listener: bridge)
        } catch {
            setupError = errorMessage(error)
        }
        settingsObserver = NotificationCenter.default.addObserver(forName: .aiSettingsChanged, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.settingsChanged() }
        }
    }

    deinit {
        if let settingsObserver { NotificationCenter.default.removeObserver(settingsObserver) }
    }

    static func unchosenLabel(_ s: AiSettings) -> String {
        let m = s.model.trimmingCharacters(in: .whitespaces)
        return m.isEmpty || m.lowercased() == "auto" ? "Auto · chosen when you send" : m
    }

    /// The text of the panel header.
    var headerLabel: String { header?.label ?? unchosenLabel }

    /// Settings › AI was saved: re-read web access and let the core switch the open conversation's model
    /// (BUG-kind-narwhal-3X5U D4). The outcome arrives as `modelCleared` / `modelSelected` / `notice` / `error`.
    func settingsChanged() {
        let s = loadAiSettings()
        webAccess = s.webAccess
        if header == nil { unchosenLabel = Self.unchosenLabel(s) }
        core?.modelSettingChanged()
    }

    var hasKey: Bool { keyStatus.present || ProcessInfo.processInfo.environment["PLANNER_EXPLORER_AI_MOCK"] != nil }
    var autoExplanation: String { header?.explanation ?? autoModelExplanation() }

    func refreshKeyStatus() { keyStatus = apiKeyStatus() }

    /// The item or spec the conversation is about follows the selected tab.
    func setContext(_ path: String?) { core?.setContext(mdPath: path) }

    // MARK: Actions

    /// Sends the composer's text: the user's own instruction for the assistant.
    func send() {
        guard !isRunning else { return }
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        draft = ""
        entries.append(AssistantEntry(kind: .user, text: text))
        start { $0.send(text: text) }
    }

    func run(_ action: QuickAction) {
        workspace.chatVisible = true
        if action == .expand {
            // The transcript shows the instruction that is sent (the core adds the file name and the rules).
            let s = loadAiSettings()
            let instruction = s.expandInstruction.trimmingCharacters(in: .whitespacesAndNewlines)
            entries.append(AssistantEntry(kind: .user, text: instruction.isEmpty ? defaultExpandInstruction() : instruction))
        } else {
            entries.append(AssistantEntry(kind: .user, text: action.title + (workspace.selected.map { ": \($0.displayName)" } ?? "")))
        }
        switch action {
        case .complete: start { $0.completeWithAi() }
        case .expand: start { $0.expandSpec() }
        case .checkProgress: start { $0.checkProgress() }
        case .checkFolder:
            guard let f = workspace.selectedFolder else { return }
            start { $0.checkFolder(folder: f) }
        }
    }

    private func start(_ go: @escaping (Assistant) -> Void) {
        guard let core else { entries.append(AssistantEntry(kind: .error, text: setupError ?? "The assistant couldn't start.")); return }
        workspace.saveAll()
        setContext(workspace.selected?.path)
        lastAction = { go(core) }
        isRunning = true
        go(core)
    }

    func stop() { core?.stop() }

    func retry() {
        guard let core else { return }
        isRunning = true
        core.retry()
    }

    func newConversation() {
        core?.newConversation()
        entries = []
        header = nil
        unchosenLabel = Self.unchosenLabel(loadAiSettings())
        cost = 0
        review = nil
    }

    func answer(_ entry: AssistantEntry, _ answers: [String]) {
        guard let i = entries.firstIndex(where: { $0.id == entry.id }) else { return }
        entries[i].answered = true
        let summary = zip(entry.questions, answers).map { "\($0.question) → \($1)" }.joined(separator: "\n")
        entries.append(AssistantEntry(kind: .user, text: summary))
        core?.answer(requestId: entry.requestID, answers: answers)
    }

    func toggleWeb() {
        webAccess.toggle()
        core?.setWebAccess(on: webAccess)
    }

    func stopAll() { core?.stop() }

    // MARK: Review

    func apply(_ decisions: [FileDecision]) {
        guard let core else { return }
        do {
            let r = try core.applyReview(decisions: decisions)
            review = nil
            showReview = false
            workspace.refresh()
            var parts: [String] = []
            if !r.written.isEmpty { parts.append("Wrote \(r.written.count) file\(r.written.count == 1 ? "" : "s")") }
            if !r.createdItems.isEmpty { parts.append("created \(r.createdItems.count) item\(r.createdItems.count == 1 ? "" : "s")") }
            if !r.skipped.isEmpty { parts.append("skipped \(r.skipped.count)") }
            if !r.refused.isEmpty { parts.append("refused \(r.refused.count)") }
            if !r.conflicts.isEmpty {
                entries.append(AssistantEntry(kind: .notice, text: "Not written because they changed on disk during the run: \(r.conflicts.joined(separator: ", ")). Run the request again to start from the new text."))
            }
            for f in r.refused {
                entries.append(AssistantEntry(kind: .notice, text: "Not written: \(f.path). \(f.reason)"))
            }
            workspace.windowController?.flash(parts.isEmpty ? "No changes written." : parts.joined(separator: ", ") + ".")
            // After the sheet has gone: an open file with unsaved edits asks before it is reloaded.
            let written = r.written, created = r.createdItems.first
            DispatchQueue.main.async { [weak self] in
                guard let ws = self?.workspace else { return }
                for p in written { ws.reloadOpenDocument(p, askIfDirty: true) }
                if let created { ws.open(created) }
            }
        } catch {
            workspace.report(error)
        }
    }

    func discardReview() {
        core?.discardReview()
        review = nil
        showReview = false
    }

    /// After a conflict: drop the review and run the same request again on the new text.
    func runAgain() {
        discardReview()
        if let lastAction { isRunning = true; lastAction() }
    }

    // MARK: Events

    func handle(_ event: AssistantEvent) {
        switch event {
        case .started:
            isRunning = true
        case .modelSelected(let h):
            header = h
        case .modelCleared(_, let label):
            header = nil
            unchosenLabel = label
        case .notice(let text):
            entries.append(AssistantEntry(kind: .notice, text: text))
        case .textDelta(let text):
            if let last = entries.last, last.kind == .assistant {
                entries[entries.count - 1].text += text
            } else {
                entries.append(AssistantEntry(kind: .assistant, text: text))
            }
        case .toolActivity(let summary):
            entries.append(AssistantEntry(kind: .tool, text: summary))
        case .questions(let id, let questions):
            entries.append(AssistantEntry(kind: .questions, text: "", questions: questions, requestID: id))
        case .cost(let total):
            cost = total
        case .reviewReady(let r):
            review = r
            showReview = true
        case .error(let e):
            entries.append(AssistantEntry(kind: .error, text: e.message, error: e))
            if e.kind == .keyRejected || e.kind == .noKey { refreshKeyStatus() }
        case .finished:
            isRunning = false
        }
    }

    /// For UI tests and the status line: "web on" / "web off".
    var webLabel: String { webAccess ? "Web access on" : "Web access off" }
}
