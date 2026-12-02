// SPDX-License-Identifier: Apache-2.0
import SwiftUI
import AppKit
import MarkdownCore

/// The Settings tab on screen; `AppDelegate.showSettings(tab:)` sets it so a window can open on a given tab.
final class SettingsNavigator: ObservableObject {
    enum Tab: Hashable { case general, editor, preview, ai }
    static let shared = SettingsNavigator()
    @Published var tab: Tab = .general
}

struct SettingsView: View {
    @ObservedObject var s = AppSettings.shared
    @ObservedObject var nav = SettingsNavigator.shared

    var body: some View {
        TabView(selection: $nav.tab) {
            Form {
                Toggle("Reopen repos and items at launch", isOn: $s.restoreSession)
                Toggle("Open repos in the current window (hold ⌥ for a new window)", isOn: $s.openReposInSameWindow)
                Toggle("Show folders that aren't planner folders (greyed out)", isOn: $s.showOtherFolders)
                Toggle("Give items ids automatically when their folder is opened", isOn: $s.autoAssignIDs)
                Toggle("Set “updated” to today when an item is saved", isOn: $s.autoUpdateDate)
            }
            .tabItem { Label("General", systemImage: "list.bullet.clipboard") }
            .tag(SettingsNavigator.Tab.general)
            Form {
                Picker("Font", selection: $s.fontName) {
                    Text("SF Mono").tag("SF Mono")
                    Text("System").tag("System")
                    Text("Menlo").tag("Menlo")
                }
                Stepper("Size: \(Int(s.fontSize))", value: $s.fontSize, in: 9...32)
                Stepper(String(format: "Line height: %.2f", s.lineHeight), value: $s.lineHeight, in: 1...2, step: 0.05)
                Toggle("Wrap lines", isOn: $s.softWrap)
                Toggle("Line numbers", isOn: $s.lineNumbers)
                Toggle("Indent with spaces", isOn: $s.useSpaces)
                Stepper("Tab width: \(s.tabWidth)", value: $s.tabWidth, in: 1...8)
                Toggle("Close brackets and quotes", isOn: $s.autoPair)
                Toggle("Check spelling", isOn: $s.spellCheck)
                Toggle("Format tables when leaving them", isOn: $s.autoFormatTables)
                Toggle("Table toolbar", isOn: $s.showTableToolbar)
                Toggle("Preview images on hover", isOn: $s.imageHoverPreview)
                Toggle("Convert pasted images to PNG", isOn: $s.convertImagesToPNG)
            }
            .tabItem { Label("Editor", systemImage: "character.cursor.ibeam") }
            .tag(SettingsNavigator.Tab.editor)
            Form {
                Picker("Theme", selection: $s.previewTheme) {
                    Text("System").tag("system"); Text("Light").tag("light"); Text("Dark").tag("dark")
                }
                Toggle("Show front matter", isOn: $s.showFrontMatter)
                Toggle("Load remote images", isOn: $s.loadRemoteImages)
                TextField("Custom CSS file", text: $s.customCSSPath)
            }
            .tabItem { Label("Preview", systemImage: "eye") }
            .tag(SettingsNavigator.Tab.preview)
            AISettingsView()
                .tabItem { Label("AI", systemImage: "sparkles") }
                .tag(SettingsNavigator.Tab.ai)
        }
        .formStyle(.grouped)
        .frame(width: 560, height: 520)
    }
}
