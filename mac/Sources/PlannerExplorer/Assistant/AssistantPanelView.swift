// SPDX-License-Identifier: Apache-2.0
import SwiftUI
import AppKit

/// The assistant side panel (⇧⌘L): model header, web toggle, cost, transcript, clarifying questions, a splitter
/// and the composer for custom instructions. Proposed changes open in the review sheet when a run ends. The quick
/// actions sit above the item list; Expand Spec and the attach buttons sit under the editor.
struct AssistantPanelView: View {
    @ObservedObject var model: AssistantModel
    @ObservedObject var workspace: Workspace
    @AppStorage(ComposerHeight.key) private var composerHeight = ComposerHeight.defaultHeight
    @State private var liveHeight: Double?

    /// Height of the composer around its message box: caption, spacing and padding.
    private static let composerChrome: Double = 44

    var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            if !model.hasKey {
                NoKeyView(model: model)
            } else {
                GeometryReader { geo in
                    let maximum = geo.size.height - ComposerHeight.transcriptMinimum - 6 - Self.composerChrome
                    let height = liveHeight ?? ComposerHeight.effective(saved: composerHeight, maximum: maximum)
                    VStack(spacing: 0) {
                        transcript
                            .frame(maxHeight: .infinity)
                        ComposerSplitter(saved: $composerHeight, live: $liveHeight, maximum: maximum)
                        Composer(model: model, height: height)
                    }
                }
            }
        }
        .frame(minWidth: 300)
        .background(Color(nsColor: .windowBackgroundColor))
        .sheet(isPresented: $model.showReview) {
            if let review = model.review {
                ReviewSheet(model: model, review: review)
            }
        }
    }

    private var header: some View {
        HStack(spacing: 8) {
            Image(systemName: "sparkles").foregroundStyle(.orange)
            Text(model.headerLabel)
                .font(.caption)
                .lineLimit(2)
                .help(model.autoExplanation)
                .accessibilityIdentifier("modelHeader")
            Spacer(minLength: 4)
            Text(String(format: "$%.4f", model.cost))
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
                .help("The conversation's running cost on OpenRouter")
                .accessibilityIdentifier("assistantCost")
            Button { model.toggleWeb() } label: {
                Image(systemName: model.webAccess ? "globe" : "globe.badge.chevron.backward")
                    .foregroundStyle(model.webAccess ? Color.accentColor : Color.secondary)
                    .overlay(model.webAccess ? nil : Image(systemName: "line.diagonal").foregroundStyle(.secondary))
            }
            .buttonStyle(.borderless)
            .help(model.webAccess ? "Web access is on: the assistant can search the web. Click to turn it off." : "Web access is off. Click to turn it on.")
            .accessibilityIdentifier("webToggle")
            .accessibilityLabel(model.webLabel)
            .accessibilityValue(model.webAccess ? "on" : "off")
            Button { model.newConversation() } label: { Image(systemName: "square.and.pencil") }
                .buttonStyle(.borderless)
                .help("New conversation (picks the model again)")
                .disabled(model.isRunning)
                .accessibilityIdentifier("newConversation")
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
    }

    private var transcript: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 8) {
                    if model.entries.isEmpty {
                        Text("Ask about the current item or spec, or use Complete with AI. Proposed changes are shown for review before anything is written.")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .padding(.top, 12)
                    }
                    ForEach(model.entries) { entry in
                        EntryView(entry: entry, model: model)
                            .id(entry.id)
                    }
                    if model.isRunning {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.small)
                            Text("Working…").font(.caption).foregroundStyle(.secondary)
                        }
                        .id("working")
                    }
                }
                .padding(10)
            }
            .onChange(of: model.entries) { _, entries in
                if let last = entries.last { withAnimation { proxy.scrollTo(last.id, anchor: .bottom) } }
            }
        }
        .accessibilityIdentifier("assistantTranscript")
    }
}

struct EntryView: View {
    let entry: AssistantEntry
    @ObservedObject var model: AssistantModel

    var body: some View {
        switch entry.kind {
        case .user:
            Text(entry.text)
                .textSelection(.enabled)
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 8).fill(Color.accentColor.opacity(0.12)))
        case .assistant:
            Text(LocalizedStringKey(entry.text))
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("assistantReply")
        case .tool:
            Label(entry.text, systemImage: "wrench.and.screwdriver")
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
        case .notice:
            Label(entry.text, systemImage: "info.circle")
                .font(.caption)
                .foregroundStyle(.secondary)
        case .error:
            ErrorEntryView(entry: entry, model: model)
        case .questions:
            QuestionCards(entry: entry, model: model)
        }
    }
}

struct ErrorEntryView: View {
    let entry: AssistantEntry
    @ObservedObject var model: AssistantModel

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label(entry.text, systemImage: "exclamationmark.triangle.fill")
                .foregroundStyle(.red)
                .textSelection(.enabled)
            HStack {
                if entry.error?.retryable == true {
                    Button("Retry") { model.retry() }.disabled(model.isRunning)
                }
                if entry.error?.kind == .keyRejected || entry.error?.kind == .noKey {
                    Button("Open Settings") { AppDelegate.shared?.showSettings(tab: .ai) }
                }
                if let link = entry.error?.link, !link.isEmpty, let url = URL(string: link) {
                    Link(entry.error?.kind == .outOfCredit ? "Add credits on OpenRouter" : "OpenRouter keys", destination: url)
                }
            }
            .controlSize(.small)
        }
        .padding(8)
        .background(RoundedRectangle(cornerRadius: 8).fill(Color.red.opacity(0.08)))
    }
}

/// `ask_user`: 1–4 questions, each with its options plus "Other".
struct QuestionCards: View {
    let entry: AssistantEntry
    @ObservedObject var model: AssistantModel
    @State private var picks: [String: String] = [:]
    @State private var other: [String: String] = [:]

    private static let otherTag = "\u{1}other"

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label("The assistant has questions", systemImage: "questionmark.bubble").font(.caption.bold())
            ForEach(entry.questions) { q in
                GroupBox {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(q.question).font(.callout.bold()).fixedSize(horizontal: false, vertical: true)
                        Picker("", selection: Binding(get: { picks[q.question] ?? "" }, set: { picks[q.question] = $0 })) {
                            ForEach(q.options, id: \.self) { Text($0).tag($0) }
                            Text("Other").tag(Self.otherTag)
                        }
                        .pickerStyle(.radioGroup)
                        .labelsHidden()
                        .accessibilityIdentifier("question:\(q.question)")
                        if picks[q.question] == Self.otherTag {
                            TextField("Your answer", text: Binding(get: { other[q.question] ?? "" }, set: { other[q.question] = $0 }))
                                .textFieldStyle(.roundedBorder)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            HStack {
                Spacer()
                Button("Answer") { model.answer(entry, answers) }
                    .keyboardShortcut(.defaultAction)
                    .disabled(entry.answered || !complete)
                    .accessibilityIdentifier("answerQuestions")
            }
        }
        .disabled(entry.answered)
        .opacity(entry.answered ? 0.6 : 1)
    }

    private var answers: [String] {
        entry.questions.map { q in
            let p = picks[q.question] ?? ""
            return p == Self.otherTag ? (other[q.question] ?? "") : p
        }
    }

    private var complete: Bool { !answers.contains { $0.trimmingCharacters(in: .whitespaces).isEmpty } }
}

/// Complete with AI, Check Progress and Check Folder, above the item list. When the column is too narrow for the
/// labels, the buttons show icons only (the title is the tooltip and accessibility label); labels are never cut off.
struct QuickActionBar: View {
    @ObservedObject var model: AssistantModel
    @ObservedObject var workspace: Workspace

    var body: some View {
        ViewThatFits(in: .horizontal) {
            row(labels: true)
            row(labels: false)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
    }

    private func row(labels: Bool) -> some View {
        HStack(spacing: labels ? 10 : 14) {
            ForEach(QuickAction.barCases) { a in
                Button { workspace.runQuickAction(a) } label: {
                    if labels {
                        Label(a.title, systemImage: a.symbol).font(.caption).lineLimit(1).fixedSize()
                    } else {
                        Image(systemName: a.symbol)
                    }
                }
                .buttonStyle(.borderless)
                .help(labels ? a.help : "\(a.title): \(a.help)")
                .disabled(model.isRunning || !a.isAvailable(workspace))
                .accessibilityLabel(a.title)
                .accessibilityIdentifier("quick:\(a.rawValue)")
            }
            Spacer(minLength: 0)
        }
    }
}

/// The composer: the user's own instruction for the assistant. Files reach the assistant as item attachments
/// (the strip under the editor), not through the composer.
struct Composer: View {
    @ObservedObject var model: AssistantModel
    let height: Double

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Custom instructions")
                .font(.caption)
                .foregroundStyle(.secondary)
                .accessibilityIdentifier("customInstructionsCaption")
            HStack(alignment: .bottom, spacing: 6) {
                ComposerTextView(text: $model.draft,
                                 placeholder: "Type your own instruction for the assistant, or use Expand Spec below the editor…",
                                 isRunning: model.isRunning,
                                 onSend: { model.send() })
                    .frame(height: height)
                if model.isRunning {
                    Button { model.stop() } label: { Image(systemName: "stop.circle.fill").font(.title3) }
                        .buttonStyle(.borderless)
                        .help("Stop")
                        .accessibilityIdentifier("stopRun")
                } else {
                    Button { model.send() } label: { Image(systemName: "arrow.up.circle.fill").font(.title3) }
                        .buttonStyle(.borderless)
                        .keyboardShortcut(.return, modifiers: .command)
                        .disabled(model.draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        .help("Send (⌘Return). Return also sends; Shift+Return for a new line.")
                        .accessibilityIdentifier("sendMessage")
                }
            }
        }
        .padding(10)
    }
}

/// Shown instead of the conversation when no OpenRouter key is set.
struct NoKeyView: View {
    @ObservedObject var model: AssistantModel
    @State private var key = ""
    @State private var message: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Connect an AI model").font(.headline)
            Text("The assistant talks to OpenRouter with your own API key, so you choose and pay for the model. Everything except the AI works without a key.")
                .fixedSize(horizontal: false, vertical: true)
                .foregroundStyle(.secondary)
            Link("Create a key at openrouter.ai/keys", destination: URL(string: "https://openrouter.ai/keys")!)
            SecureField("Paste your OpenRouter API key", text: $key)
                .textFieldStyle(.roundedBorder)
                .accessibilityIdentifier("noKeyField")
            HStack {
                Button("Save Key") {
                    do {
                        try saveApiKey(key: key)
                        key = ""
                        message = nil
                        model.refreshKeyStatus()
                    } catch { message = errorMessage(error) }
                }
                .disabled(key.trimmingCharacters(in: .whitespaces).isEmpty)
                Spacer()
            }
            if let message { Text(message).foregroundStyle(.red).font(.caption) }
            Spacer()
        }
        .padding(14)
    }
}
