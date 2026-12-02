// SPDX-License-Identifier: Apache-2.0
import Foundation

/// Picks up changes made outside the app (Finder, git, editors, coding agents). The watching itself is done by the
/// Rust core (`notify`, debounced to 300 ms); this forwards its callbacks to the main actor.
final class RepoChangeForwarder: RepoChangeListener, @unchecked Sendable {
    private let onChange: @MainActor ([String]) -> Void
    init(_ onChange: @escaping @MainActor ([String]) -> Void) { self.onChange = onChange }
    func changed(paths: [String]) {
        DispatchQueue.main.async { [onChange] in MainActor.assumeIsolated { onChange(paths) } }
    }
}

@MainActor
final class RepoWatcherHandle {
    private var core: RepoWatcher?
    private let root: URL
    private let forwarder: RepoChangeForwarder

    init(root: URL, onChange: @escaping @MainActor ([String]) -> Void) {
        self.root = root
        forwarder = RepoChangeForwarder(onChange)
    }

    func start() { core = try? RepoWatcher.start(root: root.path, listener: forwarder) }
    func stop() { core?.stop(); core = nil }
}
