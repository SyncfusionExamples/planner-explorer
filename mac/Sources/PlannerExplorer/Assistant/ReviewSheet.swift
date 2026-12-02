// SPDX-License-Identifier: Apache-2.0
import SwiftUI

/// The review of a run's proposed changes: each changed file as a diff with per-hunk Accept / Reject, plus
/// Accept All / Reject All. Only accepted hunks are written (by the core, atomically).
struct ReviewSheet: View {
    @ObservedObject var model: AssistantModel
    let review: Review
    @State private var selectedPath: String?
    /// path → hunk index → accepted?
    @State private var decisions: [String: [UInt32: Bool]] = [:]
    @State private var confirmDiscard = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Review proposed changes").font(.title3.bold())
                Spacer()
                Text("\(acceptedCount) of \(totalCount) changes accepted").foregroundStyle(.secondary).font(.callout)
                    .accessibilityIdentifier("reviewCount")
            }
            .padding(14)
            Divider()
            HSplitView {
                List(review.files, id: \.path, selection: $selectedPath) { f in
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 4) {
                            if f.isNew { Text("NEW").font(.caption2.bold()).foregroundStyle(.green) }
                            if f.changedOnDisk { Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange) }
                            Text((f.path as NSString).lastPathComponent == "README.md" ? ((f.path as NSString).deletingLastPathComponent as NSString).lastPathComponent : (f.path as NSString).lastPathComponent)
                                .lineLimit(1)
                        }
                        Text(f.path).font(.caption2).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                    }
                    .tag(f.path)
                }
                .frame(minWidth: 200, idealWidth: 240, maxWidth: 320)
                .accessibilityIdentifier("reviewFiles")
                ScrollView {
                    if let f = current {
                        FileDiffView(file: f, decisions: binding(for: f), onRunAgain: { model.runAgain() })
                            .id(f.path)
                            .padding(12)
                    }
                }
                .frame(minWidth: 420)
            }
            Divider()
            HStack {
                Button("Reject All") { setAll(false) }.accessibilityIdentifier("rejectAll")
                Button("Accept All") { setAll(true) }.accessibilityIdentifier("acceptAll")
                Spacer()
                // Esc lands here too; nothing is dropped without asking (BUG-hearty-dolphin-E89H).
                Button("Discard", role: .cancel) { confirmDiscard = true }
                    .keyboardShortcut(.cancelAction)
                    .accessibilityIdentifier("discardReview")
                Button("Write Accepted Changes") { model.apply(fileDecisions); dismiss() }
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("applyReview")
            }
            .padding(14)
        }
        .frame(minWidth: 820, minHeight: 560)
        .interactiveDismissDisabled()
        .alert("Discard all proposed changes?", isPresented: $confirmDiscard) {
            Button("Discard", role: .destructive) { model.discardReview(); dismiss() }
                .accessibilityIdentifier("confirmDiscard")
            Button("Cancel", role: .cancel) {}
                .accessibilityIdentifier("cancelDiscard")
        } message: {
            Text("Nothing will be written.")
        }
        .onAppear { resetDecisions() }
        // A new review can replace the one on show (Check Folder); start it from its own defaults.
        .onChange(of: review) { _, _ in resetDecisions() }
    }

    /// Everything starts accepted except changes to files that changed on disk, which can't be accepted.
    private func resetDecisions() {
        if selectedPath == nil || !review.files.contains(where: { $0.path == selectedPath }) { selectedPath = review.files.first?.path }
        decisions = Dictionary(uniqueKeysWithValues: review.files.map { f in
            (f.path, Dictionary(uniqueKeysWithValues: f.hunks.map { ($0.index, !f.changedOnDisk) }))
        })
    }

    private var current: FileReview? { review.files.first { $0.path == selectedPath } ?? review.files.first }
    private var totalCount: Int { review.files.reduce(0) { $0 + $1.hunks.count } }
    private var acceptedCount: Int { review.files.reduce(0) { n, f in n + f.hunks.filter { isAccepted(f, $0.index) }.count } }

    /// A hunk missing from the map has its default state, never "rejected" by accident.
    private func isAccepted(_ f: FileReview, _ index: UInt32) -> Bool {
        if f.changedOnDisk { return false }
        return decisions[f.path]?[index] ?? true
    }

    private func binding(for f: FileReview) -> Binding<[UInt32: Bool]> {
        Binding(get: { Dictionary(uniqueKeysWithValues: f.hunks.map { ($0.index, isAccepted(f, $0.index)) }) },
                set: { decisions[f.path] = $0 })
    }

    private func setAll(_ on: Bool) {
        for f in review.files { decisions[f.path] = Dictionary(uniqueKeysWithValues: f.hunks.map { ($0.index, on && !f.changedOnDisk) }) }
    }

    private var fileDecisions: [FileDecision] {
        review.files.map { f in
            FileDecision(path: f.path, acceptedHunks: f.hunks.map(\.index).filter { isAccepted(f, $0) })
        }
    }
}

struct FileDiffView: View {
    let file: FileReview
    @Binding var decisions: [UInt32: Bool]
    let onRunAgain: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(file.path).font(.headline).textSelection(.enabled)
            if file.changedOnDisk {
                HStack {
                    Label("This file changed on disk after the run started, so its changes can't be accepted. Run the request again to start from the new text.", systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.orange)
                    Button("Run Again", action: onRunAgain)
                }
            }
            if file.isNew {
                Text("New file").font(.caption).foregroundStyle(.secondary)
            }
            ForEach(file.hunks, id: \.index) { hunk in
                VStack(alignment: .leading, spacing: 0) {
                    HStack {
                        Text(hunk.header).font(.caption.monospaced()).foregroundStyle(.secondary)
                        Spacer()
                        let accepted = decisions[hunk.index] == true
                        Button { decisions[hunk.index] = false } label: { Label("Reject", systemImage: "xmark") }
                            .tint(accepted ? nil : .red)
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                            .accessibilityIdentifier("reject:\(hunk.index)")
                        Button { decisions[hunk.index] = true } label: { Label("Accept", systemImage: "checkmark") }
                            .tint(accepted ? .green : nil)
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                            .disabled(file.changedOnDisk)
                            .help(file.changedOnDisk ? "This file changed on disk during the run. Use Run Again." : "")
                            .accessibilityIdentifier("accept:\(hunk.index)")
                    }
                    .padding(6)
                    .background(Color.secondary.opacity(0.08))
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(hunk.lines.enumerated()), id: \.offset) { _, line in
                            Text((line.tag == " " ? "  " : line.tag + " ") + line.text)
                                .font(.system(size: 12, design: .monospaced))
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 6)
                                .background(line.tag == "+" ? Color.green.opacity(0.15) : line.tag == "-" ? Color.red.opacity(0.15) : Color.clear)
                        }
                    }
                    .textSelection(.enabled)
                    .opacity(decisions[hunk.index] == false ? 0.45 : 1)
                }
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(Color.secondary.opacity(0.3)))
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("hunk:\(hunk.index)")
                .accessibilityValue(decisions[hunk.index] == true ? "accepted" : "rejected")
            }
        }
    }
}
