// SPDX-License-Identifier: Apache-2.0
import SwiftUI
import MarkdownCore

/// Centre of the window: tabs, banners, find bar, editor/preview/review and the status bar.
struct ContentAreaView: View {
    @ObservedObject var workspace: Workspace
    let controller: WorkspaceWindowController
    @ObservedObject var findBar: FindBarModel
    @State private var dropTargeted = false

    var body: some View {
        VStack(spacing: 0) {
            if !workspace.tabs.isEmpty {
                TabBarView(workspace: workspace)
                Divider()
            }
            if let doc = workspace.selected, !doc.isPendingNewFile {
                ItemHeaderView(workspace: workspace, document: doc)
                DocumentTabsBar(workspace: workspace, document: doc)
                Divider()
            }
            if workspace.showFindBar && workspace.mode.showsEditor {
                FindBarView(model: findBar, workspace: workspace)
                Divider()
            }
            ZStack {
                ContainerHost(view: controller.container)
                if let doc = workspace.selected, doc.showAttachments {
                    AttachmentsTabView(workspace: workspace, document: doc)
                        .background(Color(nsColor: .textBackgroundColor))
                }
                if workspace.tabs.isEmpty {
                    EmptyStateView(workspace: workspace)
                }
            }
            .overlay(dropTargeted ? RoundedRectangle(cornerRadius: 8).stroke(Color.accentColor, lineWidth: 3).padding(4) : nil)
            .onDrop(of: [.fileURL], isTargeted: $dropTargeted) { providers in
                loadURLs(providers) { controller.openDropped($0) }
                return true
            }
            if let doc = workspace.selected {
                EditorActionStrip(workspace: workspace, document: doc, model: workspace.chat)
                Divider()
                StatusBarView(status: doc.editor.status, workspace: workspace, document: doc)
            }
        }
    }

}

struct ContainerHost: NSViewRepresentable {
    let view: NSView
    func makeNSView(context: Context) -> NSView { view }
    func updateNSView(_ nsView: NSView, context: Context) {}
}

struct EmptyStateView: View {
    @ObservedObject var workspace: Workspace
    var body: some View {
        VStack(spacing: 14) {
            Image(systemName: "list.bullet.clipboard").font(.system(size: 44)).foregroundStyle(.tertiary)
            if workspace.plannerFolders.isEmpty {
                Text("This repo has no planner folders yet").font(.title3).foregroundStyle(.secondary)
                Text("Set it up in one click, or create a folder named bugs, features, plans or issues, or any name you like.").foregroundStyle(.tertiary)
                HStack {
                    Button(workspace.setupNeedsSpec ? "Set Up Repo (spec.md and plans)" : "Set Up Repo (plans)") { workspace.initialize() }
                        .keyboardShortcut(.defaultAction)
                        .help("Creates \(workspace.setupNeedsSpec ? "spec.md at the top of the repo and " : "").plans/ with features and bugs folders and agent instructions")
                    Button("New Planner Folder…") { workspace.newFolder() }
                }
            } else {
                Text("Choose an item in the sidebar, or create one").font(.title3).foregroundStyle(.secondary)
                HStack {
                    Button("New Feature…") { workspace.newItem(type: .feature) }
                    Button("New Bug…") { workspace.newItem(type: .bug) }
                    Button("New Task…") { workspace.newItem(type: .task) }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color(nsColor: .textBackgroundColor))
    }
}

// MARK: Tabs

struct TabBarView: View {
    @ObservedObject var workspace: Workspace

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 0) {
                ForEach(workspace.tabs) { doc in
                    TabItemView(document: doc, workspace: workspace, selected: doc.id == workspace.selectedID, inReview: false)
                    Divider().frame(height: 18)
                }
            }
        }
        .frame(height: 30)
        .background(.bar)
    }
}

struct TabItemView: View {
    @ObservedObject var document: Document
    @ObservedObject var workspace: Workspace
    let selected: Bool
    let inReview: Bool
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 6) {
            ZStack {
                if document.isDirty && !hovering {
                    Circle().fill(Color.secondary).frame(width: 7, height: 7)
                } else {
                    Button { workspace.close(document) } label: {
                        Image(systemName: "xmark").font(.system(size: 9, weight: .bold))
                    }
                    .buttonStyle(.borderless)
                    .opacity(hovering || selected ? 1 : 0)
                }
            }
            .frame(width: 14)
            if inReview {
                Image(systemName: "sparkles").font(.caption).foregroundStyle(.orange).help("Assistant changes waiting for review")
            }
            Text(document.displayName)
                .lineLimit(1)
                .font(.system(size: 12, weight: selected ? .semibold : .regular))
        }
        .padding(.horizontal, 10)
        .frame(height: 30)
        .frame(minWidth: 90, maxWidth: 220)
        .background(selected ? Color(nsColor: .textBackgroundColor) : Color.clear)
        .contentShape(Rectangle())
        .onTapGesture { workspace.selectedID = document.id }
        .onHover { hovering = $0 }
        .help(document.displayName)
        .contextMenu {
            Button("Close Tab") { workspace.close(document) }
            Button("Close Other Tabs") { workspace.tabs.filter { $0.id != document.id }.forEach { workspace.close($0) } }
            if !document.isPendingNewFile {
                Divider()
                Button("Export as PDF…") { if let wc = workspace.windowController { Exporter.exportPDF(document.path, from: wc) } }
                Button("Reveal in Finder") { NSWorkspace.shared.activateFileViewerSelecting([document.fileURL]) }
                Button("Copy Path") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(document.path, forType: .string) }
            }
        }
    }
}

// MARK: Status bar

struct StatusBarView: View {
    @ObservedObject var status: EditorStatus
    @ObservedObject var workspace: Workspace
    @ObservedObject var document: Document

    var body: some View {
        HStack(spacing: 14) {
            if status.isSelection { Text("Selection:").foregroundStyle(.secondary) }
            Text("\(status.words) words")
            Text("\(status.characters) characters")
            Text("\(status.readingMinutes) min read")
            Spacer()
            if status.busyCount > 0 {
                ProgressView().controlSize(.mini)
                Text("Adding image…").foregroundStyle(.secondary)
            }
            if let message = status.message {
                Text(message).lineLimit(1).truncationMode(.middle).foregroundStyle(.secondary).help(message)
            }
            if workspace.mode.showsPreview && workspace.previewDiagramCount > 0 {
                Text("\(workspace.previewDiagramCount) diagram\(workspace.previewDiagramCount == 1 ? "" : "s")")
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier("diagramCount")
            }
            if workspace.mode.showsEditor {
                Text("Ln \(status.line), Col \(status.column)")
            } else {
                Text("Preview").foregroundStyle(.secondary)
            }
        }
        .font(.system(size: 11))
        .monospacedDigit()
        .padding(.horizontal, 12)
        .frame(height: 22)
        .background(.bar)
    }
}

/// The Spec (or Item) and Attachments tabs of the open document (spec 7.2).
struct DocumentTabsBar: View {
    @ObservedObject var workspace: Workspace
    @ObservedObject var document: Document

    var body: some View {
        HStack {
            Picker("", selection: $document.showAttachments) {
                Text(workspace.isSpec(document.path) ? "Spec" : "Item").tag(false)
                Text("Attachments").tag(true)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .fixedSize()
            .accessibilityIdentifier("documentTabs")
            Spacer()
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 4)
    }
}
