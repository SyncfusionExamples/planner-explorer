// SPDX-License-Identifier: Apache-2.0
import SwiftUI

/// Settings › AI: the OpenRouter API key (with Test), the model (Auto or a picked one), web access, the Expand Spec
/// instruction and the blend weights of the auto rule. Saved in the core's `config.toml`; the key goes to the macOS
/// Keychain. Every save posts `.aiSettingsChanged`, so open conversations switch model at once.
struct AISettingsView: View {
    enum ModelMode: Hashable { case auto, picked }

    @State private var settings = loadAiSettings()
    @State private var status = apiKeyStatus()
    @State private var newKey = ""
    @State private var testResult: String?
    @State private var testing = false
    @State private var models: [ModelInfo] = []
    @State private var loadingModels = false
    @State private var search = ""
    @State private var showAdvanced = false
    @State private var error: String?
    /// Auto or Choose a model, independent of `settings.model` until a model is picked (D1).
    @State private var mode: ModelMode = .auto
    @State private var selectedID: String?
    @State private var modelError: String?
    @State private var expandText = ""
    @State private var expandSave: Task<Void, Never>?

    var body: some View {
        Form {
            Section("OpenRouter API key") {
                if status.present {
                    LabeledContent("Key", value: "•••• \(status.lastFour)")
                    Text(status.description).font(.caption).foregroundStyle(.secondary)
                }
                SecureField(status.present ? "Replace the key" : "Paste your OpenRouter API key", text: $newKey)
                    .accessibilityIdentifier("apiKeyField")
                HStack {
                    Button("Save Key") { saveKey() }.disabled(newKey.trimmingCharacters(in: .whitespaces).isEmpty)
                    Button(testing ? "Testing…" : "Test") { test() }.disabled(testing || (!status.present && newKey.isEmpty))
                        .accessibilityIdentifier("testKey")
                    if status.present { Button("Remove Key", role: .destructive) { removeKey() } }
                    Spacer()
                    Link("Get a key", destination: URL(string: "https://openrouter.ai/keys")!)
                }
                if let testResult { Text(testResult).font(.callout).textSelection(.enabled) }
            }
            Section("Model") {
                Picker("Model", selection: Binding(get: { mode }, set: { setMode($0) })) {
                    Text("Auto").tag(ModelMode.auto)
                    Text("Choose a model").tag(ModelMode.picked)
                }
                .pickerStyle(.radioGroup)
                .accessibilityIdentifier("modelMode")
                Text(autoModelExplanation()).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                if mode == .picked {
                    LabeledContent("Selected", value: isAuto ? "None yet: pick one below" : settings.model)
                        .accessibilityIdentifier("selectedModel")
                    HStack {
                        TextField("Search models", text: $search)
                            .accessibilityIdentifier("modelSearch")
                        Button(loadingModels ? "Loading…" : "Load List") { loadModels() }.disabled(loadingModels)
                    }
                    if loadingModels {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text("Loading OpenRouter's model list…").foregroundStyle(.secondary)
                        }
                        .frame(maxWidth: .infinity, minHeight: 160)
                        .accessibilityElement(children: .combine)
                        .accessibilityIdentifier("modelsLoading")
                    } else {
                        ScrollViewReader { proxy in
                            List(filteredModels, id: \.id, selection: $selectedID) { m in
                                HStack {
                                    VStack(alignment: .leading) {
                                        Text(m.name)
                                        Text(m.id).font(.caption).foregroundStyle(.secondary)
                                    }
                                    Spacer()
                                    Text(String(format: "$%.2f / $%.2f per M", m.promptPrice * 1_000_000, m.completionPrice * 1_000_000))
                                        .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                                }
                                .id(m.id)
                            }
                            .frame(height: 160)
                            .accessibilityIdentifier("modelList")
                            .onAppear { if let selectedID { proxy.scrollTo(selectedID, anchor: .center) } }
                            .onChange(of: models) { _, _ in
                                if let selectedID { DispatchQueue.main.async { proxy.scrollTo(selectedID, anchor: .center) } }
                            }
                        }
                    }
                    if let modelError {
                        HStack(alignment: .firstTextBaseline) {
                            Label(modelError, systemImage: "exclamationmark.triangle.fill")
                                .foregroundStyle(.red)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityIdentifier("modelError")
                            Spacer()
                            Button("Try Again") { loadModels() }
                                .accessibilityIdentifier("retryModels")
                        }
                    }
                }
            }
            Section("Expand Spec instruction") {
                TextEditor(text: $expandText)
                    .font(.body)
                    .frame(height: 90)
                    .accessibilityIdentifier("expandInstruction")
                Text("Sent when you click Expand Spec. The file name and the editing rules are added automatically.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                HStack {
                    Spacer()
                    Button("Reset to Default") {
                        expandText = defaultExpandInstruction()
                        saveExpand()
                    }
                    .accessibilityIdentifier("resetExpandInstruction")
                }
            }
            Section("Web access") {
                Toggle("Let the assistant search the web (OpenRouter web plugin)", isOn: Binding(get: { settings.webAccess }, set: { settings.webAccess = $0; save() }))
            }
            DisclosureGroup("Advanced: blend weights", isExpanded: $showAdvanced) {
                Stepper("Prompt weight: \(Int(settings.blendInputWeight))", value: Binding(get: { settings.blendInputWeight }, set: { settings.blendInputWeight = $0; save() }), in: 0...10)
                Stepper("Completion weight: \(Int(settings.blendOutputWeight))", value: Binding(get: { settings.blendOutputWeight }, set: { settings.blendOutputWeight = $0; save() }), in: 0...10)
            }
            if let error { Text(error).foregroundStyle(.red) }
        }
        .onAppear { appear() }
        .onDisappear { if expandSave != nil { expandSave?.cancel(); saveExpand() } }
        .onChange(of: selectedID) { _, id in pick(id) }
        .onChange(of: expandText) { _, new in
            // Saved as you type, debounced.
            expandSave?.cancel()
            guard new != settings.expandInstruction else { expandSave = nil; return }
            expandSave = Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(500))
                guard !Task.isCancelled else { return }
                saveExpand()
            }
        }
    }

    private var isAuto: Bool {
        let m = settings.model.trimmingCharacters(in: .whitespaces)
        return m.isEmpty || m.lowercased() == "auto"
    }

    private func appear() {
        settings = loadAiSettings()
        status = apiKeyStatus()
        mode = isAuto ? .auto : .picked
        selectedID = isAuto ? nil : settings.model
        let e = settings.expandInstruction.trimmingCharacters(in: .whitespacesAndNewlines)
        expandText = e.isEmpty ? defaultExpandInstruction() : settings.expandInstruction
        expandSave = nil
        if mode == .picked && models.isEmpty { loadModels() }
    }

    /// The radio buttons. Choosing a model shows the list at once and loads it; nothing is saved until a model
    /// is picked. Auto saves at once.
    private func setMode(_ m: ModelMode) {
        mode = m
        switch m {
        case .picked:
            if models.isEmpty && !loadingModels { loadModels() }
        case .auto:
            selectedID = nil
            if !isAuto { settings.model = "auto"; save() }
        }
    }

    /// A row was selected in the list (click, or arrow keys).
    private func pick(_ id: String?) {
        guard let id else { return }
        mode = .picked
        if settings.model != id { settings.model = id; save() }
    }

    private func saveExpand() {
        expandSave = nil
        settings.expandInstruction = expandText
        do { try saveAiSettings(settings: settings); error = nil } catch { self.error = errorMessage(error) }
    }

    private var filteredModels: [ModelInfo] {
        let q = search.trimmingCharacters(in: .whitespaces).lowercased()
        guard !q.isEmpty else { return models }
        return models.filter { $0.id.lowercased().contains(q) || $0.name.lowercased().contains(q) }
    }

    private func save() {
        do {
            try saveAiSettings(settings: settings)
            error = nil
            NotificationCenter.default.post(name: .aiSettingsChanged, object: nil)
        } catch { self.error = errorMessage(error) }
    }

    private func saveKey() {
        do {
            try saveApiKey(key: newKey)
            newKey = ""
            status = apiKeyStatus()
            error = nil
        } catch { self.error = errorMessage(error) }
    }

    private func removeKey() {
        do { try deleteApiKey(); status = apiKeyStatus() } catch { self.error = errorMessage(error) }
    }

    private func test() {
        testing = true
        testResult = nil
        let key = newKey.trimmingCharacters(in: .whitespaces)
        Task {
            do {
                let info = try await testApiKey(key: key.isEmpty ? nil : key)
                let credit = info.limitRemaining.map { String(format: "$%.2f remaining", $0) } ?? "no credit limit"
                testResult = "✓ \(info.label.isEmpty ? "Key works" : info.label) — \(credit)"
            } catch {
                testResult = "✗ " + errorMessage(error)
            }
            testing = false
        }
    }

    private func loadModels() {
        loadingModels = true
        modelError = nil
        Task {
            do {
                models = try await fetchModelList().sorted { $0.name < $1.name }
                if !isAuto, models.contains(where: { $0.id == settings.model }) { selectedID = settings.model }
            } catch {
                modelError = "Couldn't load the model list: " + errorMessage(error)
            }
            loadingModels = false
        }
    }
}

extension KeyStatus {
    var lastFour: String { last4 }
}
