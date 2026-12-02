// SPDX-License-Identifier: Apache-2.0
import SwiftUI
import QuickLookUI
import MarkdownCore

/// The bar above the editor: the item's id, type, status, priority, checklist progress and attachments.
struct ItemHeaderView: View {
    @ObservedObject var workspace: Workspace
    @ObservedObject var document: Document
    @State private var dropTargeted = false

    private var info: FrontMatterInfo { document.info }
    private var attachments: [AttachmentInfo] { workspace.attachments(of: document) }

    var body: some View {
        if let spec = workspace.spec(at: document.path) { specHeader(spec) } else { itemHeader }
    }

    /// A spec.md (FEAT-0018) has no id, status or attachments: just what it is and Complete with AI.
    func specHeader(_ spec: SpecFile) -> some View {
        HStack(spacing: 8) {
            Image(systemName: SpecStyle.symbol).foregroundStyle(Color(nsColor: SpecStyle.color))
            Text(spec.dir.isEmpty ? "Spec" : "Spec · \(spec.dir)").font(.callout.weight(.semibold)).lineLimit(1).fixedSize()
            Text(document.title).font(.callout).lineLimit(1).truncationMode(.tail)
                .frame(minWidth: 30, maxWidth: .infinity, alignment: .leading)
            if true {
                CompleteWithAIButton(workspace: workspace, chat: workspace.chat, document: document)
            }
            if !spec.hasPlannerFolder {
                Button(spec.dir.isEmpty ? "Create Plans Folder" : "Create Plans Folder Here") {
                    workspace.initialize(spec.dir.isEmpty ? nil : spec.dir)
                }
                .controlSize(.small)
                .fixedSize()
                .help("Create \(spec.dir.isEmpty ? "" : spec.dir + "/")plans with features and bugs folders and agent instructions")
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .background(Color(nsColor: .windowBackgroundColor))
        .help(spec.dir.isEmpty ? "The repo's spec: the big picture that features and bugs fit into." : "The spec of the “\(spec.dir)” component.")
    }

    var itemHeader: some View {
        VStack(alignment: .leading, spacing: 6) {
            // BUG-0005: chips never wrap. The title truncates first; when the row still doesn't fit, the chips
            // show icons only (their labels stay in the tooltips and for VoiceOver).
            ViewThatFits(in: .horizontal) {
                topRow(.full)
                topRow(.medium)
                topRow(.compact)
            }
            HStack(spacing: 6) {
                Image(systemName: "paperclip").foregroundStyle(.secondary).font(.caption)
                if attachments.isEmpty {
                    Text("No attachments. Drop files here, or paste images into the text.").font(.caption).foregroundStyle(.tertiary)
                } else {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 4) {
                            ForEach(attachments, id: \.file) { a in AttachmentChip(workspace: workspace, document: document, attachment: a) }
                        }
                    }
                }
                Spacer(minLength: 4)
                Button { workspace.pickAttachments(for: document) } label: { Image(systemName: "plus") }
                    .buttonStyle(.borderless).help("Attach Files…")
                    .disabled(document.inReview)
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 6)
        .background(dropTargeted ? Color.accentColor.opacity(0.12) : Color(nsColor: .windowBackgroundColor))
        .onDrop(of: [.fileURL], isTargeted: $dropTargeted) { providers in
            loadURLs(providers) { workspace.addAttachments($0, to: document) }
            return true
        }
    }

    /// How much room the header row has (BUG-0005). `.medium` drops the progress bar and shows Complete with AI
    /// and implementation/fix as icons; `.compact` shows every chip as an icon.
    enum Density { case full, medium, compact }

    /// The id, title and chips at the given density.
    func topRow(_ density: Density) -> some View {
        let compact = density == .compact
        let iconsForSecondary = density != .full
        return HStack(spacing: compact ? 6 : 8) {
            if let t = info.itemType {
                Image(systemName: t.symbol).foregroundStyle(Color(nsColor: t.color)).help(t.label)
            }
            if let id = info.id {
                Text(id).font(.system(.callout, design: .monospaced).weight(.semibold))
                    .lineLimit(1).fixedSize()
                    .textSelection(.enabled)
            } else if info.itemType != nil || document.path.hasSuffix(".md") {
                Button("Assign ID") { assignID() }
                    .controlSize(.small)
                    .fixedSize()
                    .help("Add front matter with the next free id")
                    .disabled(document.inReview)
            }
            // A small ideal width, so the title truncates before the chips lose their labels.
            Text(document.title).font(.callout).lineLimit(1).truncationMode(.tail)
                .frame(minWidth: 30, idealWidth: 60, maxWidth: .infinity, alignment: .leading)
                .help(document.title)
            if document.progress.total > 0 {
                if density == .full {
                    ProgressView(value: Double(document.progress.done), total: Double(document.progress.total))
                        .frame(width: 70)
                }
                Text("\(document.progress.done)/\(document.progress.total)").font(.caption).monospacedDigit().foregroundStyle(.secondary)
                    .fixedSize()
                    .help("\(document.progress.done) of \(document.progress.total) checklist items done")
            }
            if info.itemType != nil {
                CompleteWithAIButton(workspace: workspace, chat: workspace.chat, document: document, compact: iconsForSecondary)
            }
            if info.itemType != nil {
                ApprovalButton(approved: info.approved == true, compact: compact) { workspace.setApproved(document.path, info.approved != true) }
                    .disabled(document.inReview)
            }
            if let t = info.itemType {
                Menu {
                    ForEach(statusesFor(itemType: t), id: \.self) { s in
                        Button { workspace.setStatus(document.path, s) } label: {
                            if s == info.status { Label(s, systemImage: "checkmark") } else { Text(s) }
                        }
                    }
                } label: {
                    StatusChip(status: info.status ?? "no status")
                }
                .menuStyle(.borderlessButton).fixedSize()
                .disabled(document.inReview)
                .help("Status")
                progressMenus(t, compact: iconsForSecondary)
                Menu {
                    ForEach(priorities(), id: \.self) { p in
                        Button { workspace.setPriority(document.path, p) } label: {
                            if p == info.priority { Label(p, systemImage: "checkmark") } else { Text(p) }
                        }
                    }
                } label: {
                    if compact {
                        Image(systemName: "flag").font(.caption)
                    } else {
                        Label(info.priority ?? "priority", systemImage: "flag").font(.caption).lineLimit(1)
                    }
                }
                .menuStyle(.borderlessButton).fixedSize()
                .disabled(document.inReview)
                .help("Priority: \(info.priority ?? "none")")
                .accessibilityLabel("Priority: \(info.priority ?? "none")")
            }
        }
    }

    /// Implementation (features), fix + verified (bugs) or done (tasks), set on their own or by the status menu.
    @ViewBuilder func progressMenus(_ t: ItemType, compact: Bool = false) -> some View {
        if t == .task {
            Toggle(isOn: Binding(get: { info.done == true }, set: { workspace.setProgressField(document.path, "done", $0 ? "yes" : "no") })) {
                if !compact { Text("done").font(.caption).lineLimit(1) }
            }
            .fixedSize()
            .accessibilityLabel("Done")
            .toggleStyle(.checkbox)
            .disabled(document.inReview)
            .help("Every step of the task is done")
        } else if t == .feature {
            Menu {
                ForEach(implementationValues(), id: \.self) { v in
                    Button { workspace.setProgressField(document.path, "implementation", v) } label: {
                        if v == info.implementation { Label(v, systemImage: "checkmark") } else { Text(v) }
                    }
                }
            } label: {
                ProgressLabel(text: "implementation: " + (info.implementation ?? "—"), done: info.implementation == "done", compact: compact)
            }
            .menuStyle(.borderlessButton).fixedSize()
            .disabled(document.inReview)
            .help("How much of the feature is implemented: \(info.implementation ?? "—")")
        } else {
            Menu {
                ForEach(fixValues(), id: \.self) { v in
                    Button { workspace.setProgressField(document.path, "fix", v) } label: {
                        if v == info.fix { Label(v, systemImage: "checkmark") } else { Text(v) }
                    }
                }
            } label: {
                ProgressLabel(text: "fix: " + (info.fix ?? "—"), done: info.fix == "fixed", compact: compact)
            }
            .menuStyle(.borderlessButton).fixedSize()
            .disabled(document.inReview)
            .help("Whether the bug is fixed: \(info.fix ?? "—")")
            Toggle(isOn: Binding(get: { info.verified == true }, set: { workspace.setProgressField(document.path, "verified", $0 ? "yes" : "no") })) {
                if !compact { Text("verified").font(.caption).lineLimit(1) }
            }
            .fixedSize()
            .accessibilityLabel("Verified")
            .toggleStyle(.checkbox)
            .disabled(document.inReview)
            .help("The steps to reproduce no longer fail")
        }
    }

    private func assignID() {
        do {
            if let text = try workspace.repo.completeFrontMatterInText(mdPath: document.path, text: document.text) {
                document.editor.replaceText(with: text, actionName: "Assign ID")
                document.save()
                workspace.loadItems()
            } else {
                Prompt.error("Planner Explorer can't tell whether this is a feature or a bug. Add `type: feature` or `type: bug` to its front matter, or move it into a features or bugs folder.")
            }
        } catch { workspace.report(error) }
    }
}

/// Complete with AI: the assistant asks clarifying questions, then completes the item or spec.
struct CompleteWithAIButton: View {
    @ObservedObject var workspace: Workspace
    @ObservedObject var chat: AssistantModel
    @ObservedObject var document: Document
    var compact = false
    var body: some View {
        Button { workspace.completeWithAI(document.path) } label: {
            if compact {
                Image(systemName: "wand.and.stars").font(.caption)
            } else {
                Label("Complete with AI", systemImage: "wand.and.stars").font(.caption).lineLimit(1)
            }
        }
        .buttonStyle(.borderless)
        .fixedSize()
        .accessibilityLabel("Complete with AI")
        .disabled(chat.isRunning || document.inReview || document.isPendingNewFile)
        .help(chat.isRunning ? "The assistant is busy with another request." : QuickAction.complete.help)
    }
}

/// "Approved" / "Not approved" chip that toggles approval (FEAT-0012).
struct ApprovalButton: View {
    let approved: Bool
    var compact = false
    let toggle: () -> Void
    var body: some View {
        Button(action: toggle) {
            Group {
                if compact {
                    Image(systemName: approved ? "checkmark.seal.fill" : "hand.raised.fill")
                } else {
                    Label(approved ? "approved" : "not approved", systemImage: approved ? "checkmark.seal.fill" : "hand.raised.fill")
                        .lineLimit(1)
                }
            }
                .font(.caption.weight(.medium))
                .padding(.horizontal, 7).padding(.vertical, 2)
                .background((approved ? Color.green : Color.orange).opacity(0.16), in: Capsule())
                .foregroundStyle(approved ? Color.green : Color.orange)
        }
        .buttonStyle(.plain)
        .fixedSize()
        .accessibilityLabel(approved ? "Approved" : "Not approved")
        .help(approved ? "Approved for implementation. Click to withdraw approval (⌥⌘A)." : "Not approved: agents won't implement it. Click to approve (⌥⌘A).")
    }
}

struct ProgressLabel: View {
    let text: String
    let done: Bool
    var compact = false
    var body: some View {
        Group {
            if compact {
                Image(systemName: done ? "checkmark.circle.fill" : "circle.dashed")
            } else {
                Label(text, systemImage: done ? "checkmark.circle.fill" : "circle.dashed").lineLimit(1)
            }
        }
            .font(.caption)
            .accessibilityLabel(text)
            .foregroundStyle(done ? Color.green : .secondary)
    }
}

struct StatusChip: View {
    let status: String
    var color: Color {
        switch status {
        case "done", "verified", "fixed": return .green
        case "partial", "in-progress": return .blue
        case "confirmed", "planned": return .teal
        case "dropped", "wont-fix", "duplicate": return .gray
        case "open", "proposed": return .orange
        default: return .secondary
        }
    }
    var body: some View {
        Text(status)
            .lineLimit(1).fixedSize()
            .font(.caption.weight(.medium))
            .padding(.horizontal, 7).padding(.vertical, 2)
            .background(color.opacity(0.18), in: Capsule())
            .foregroundStyle(color)
    }
}

struct AttachmentChip: View {
    @ObservedObject var workspace: Workspace
    @ObservedObject var document: Document
    let attachment: AttachmentInfo

    var url: URL { document.directoryURL.appendingPathComponent(attachment.file) }
    var name: String { (attachment.file as NSString).lastPathComponent }

    var body: some View {
        HStack(spacing: 4) {
            Image(systemName: attachment.exists ? attachment.kind.symbol : "exclamationmark.triangle")
            Text(name).lineLimit(1)
            Text(ByteCountFormatter.string(fromByteCount: Int64(attachment.size), countStyle: .file)).foregroundStyle(.secondary)
        }
        .font(.caption)
        .padding(.horizontal, 7).padding(.vertical, 3)
        .background(Color.secondary.opacity(0.12), in: RoundedRectangle(cornerRadius: 5))
        .foregroundStyle(attachment.exists ? Color.primary : Color.orange)
        .help([attachment.file, attachment.description, attachment.exists ? "" : "Missing on disk"].filter { !$0.isEmpty }.joined(separator: "\n"))
        .onTapGesture(count: 2) { NSWorkspace.shared.open(url) }
        .contextMenu {
            Button("Open") { NSWorkspace.shared.open(url) }.disabled(!attachment.exists)
            Button("Quick Look") { AttachmentQuickLook.shared.show(url) }.disabled(!attachment.exists)
            Button("Reveal in Finder") { NSWorkspace.shared.activateFileViewerSelecting([url]) }.disabled(!attachment.exists)
            Button("Copy Link") {
                let link = attachment.kind == .image ? "![\(name)](\(attachment.file))" : "[\(name)](\(attachment.file))"
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(link, forType: .string)
            }
            Divider()
            Button("Describe…") { workspace.setAttachmentDescription(attachment.file, of: document) }.disabled(document.inReview)
            Button("Remove…", role: .destructive) { workspace.removeAttachment(attachment.file, from: document) }.disabled(document.inReview)
        }
    }
}

/// Quick Look for attachments.
@MainActor
final class AttachmentQuickLook: NSObject, QLPreviewPanelDataSource {
    static let shared = AttachmentQuickLook()
    private var url: URL?

    func show(_ url: URL) {
        self.url = url
        guard let panel = QLPreviewPanel.shared() else { return }
        panel.dataSource = self
        panel.reloadData()
        panel.makeKeyAndOrderFront(nil)
    }

    nonisolated func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int { 1 }
    nonisolated func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! {
        MainActor.assumeIsolated { (url ?? URL(fileURLWithPath: "/")) as NSURL }
    }
}

/// Reads file URLs from drop providers and hands them over on the main thread.
func loadURLs(_ providers: [NSItemProvider], _ done: @escaping @MainActor ([URL]) -> Void) {
    let group = DispatchGroup()
    var urls: [URL] = []
    let lock = NSLock()
    for p in providers where p.canLoadObject(ofClass: URL.self) {
        group.enter()
        _ = p.loadObject(ofClass: URL.self) { url, _ in
            if let url { lock.lock(); urls.append(url); lock.unlock() }
            group.leave()
        }
    }
    group.notify(queue: .main) { MainActor.assumeIsolated { done(urls) } }
}
