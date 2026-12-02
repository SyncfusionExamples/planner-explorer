// SPDX-License-Identifier: Apache-2.0
import AppKit
import Foundation

/// Launch flags:
/// - `--selftest [--repo <path>]` runs the self-test scenario (spec 10.2) against the core with the mock AI, prints
///   one PASS/FAIL line per step and exits 0 only if every step passed. No window opens.
/// - `--ui-test --repo <path>` opens that repo for XCUITest with isolated settings (a temporary config folder, no
///   Keychain, no session restore). The test sets `PLANNER_EXPLORER_AI_MOCK` for a scripted AI, and may set
///   `PLANNER_EXPLORER_UITEST_WINDOW` to `<width>x<height>` for the window's content size (clamped to its minimum).
enum LaunchFlags {
    static let args = CommandLine.arguments
    static var selftest: Bool { args.contains("--selftest") }
    static var uiTest: Bool { args.contains("--ui-test") }
    /// The window content size a UI test asks for, from `PLANNER_EXPLORER_UITEST_WINDOW` (`640x400`).
    static var uiTestWindowSize: NSSize? {
        guard uiTest, let v = ProcessInfo.processInfo.environment["PLANNER_EXPLORER_UITEST_WINDOW"] else { return nil }
        let parts = v.split(separator: "x").compactMap { Double($0) }
        return parts.count == 2 ? NSSize(width: parts[0], height: parts[1]) : nil
    }
    static var repo: String? {
        guard let i = args.firstIndex(of: "--repo"), i + 1 < args.count else { return nil }
        return args[i + 1]
    }
}

if LaunchFlags.selftest {
    var allPassed = true
    for step in runSelftest(repo: LaunchFlags.repo) {
        print(step.passed ? "PASS \(step.number) \(step.name)" : "FAIL \(step.number) \(step.name): \(step.reason)")
        if !step.passed { allPassed = false }
    }
    print(allPassed ? "Self-test passed." : "Self-test FAILED.")
    exit(allPassed ? 0 : 1)
}

if LaunchFlags.uiTest {
    // A test may pass its own config folder (to read config.toml, or to keep it across a relaunch).
    if (ProcessInfo.processInfo.environment["PLANNER_EXPLORER_CONFIG_DIR"] ?? "").isEmpty {
        let config = FileManager.default.temporaryDirectory.appendingPathComponent("planner-explorer-uitest-\(ProcessInfo.processInfo.processIdentifier)")
        try? FileManager.default.createDirectory(at: config, withIntermediateDirectories: true)
        setenv("PLANNER_EXPLORER_CONFIG_DIR", config.path, 1)
    }
    setenv("PLANNER_EXPLORER_KEYRING", "off", 1)
    // UI tests start from the default composer height unless a test relaunches to check that it was kept.
    if !LaunchFlags.args.contains("--keep-defaults") { UserDefaults.standard.removeObject(forKey: "assistantComposerHeight") }
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    withExtendedLifetime(delegate) {
        _ = NSApplicationMain(CommandLine.argc, CommandLine.unsafeArgv)
    }
}
