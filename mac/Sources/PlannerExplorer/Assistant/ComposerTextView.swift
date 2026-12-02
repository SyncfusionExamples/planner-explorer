// SPDX-License-Identifier: Apache-2.0
import SwiftUI
import AppKit

/// Limits and storage of the composer's message box height (FEAT-sunny-swan-RE5T). The height is in points, one
/// app-wide setting.
enum ComposerHeight {
    static let key = "assistantComposerHeight"
    static let defaultHeight: Double = 120
    static let minimum: Double = 56
    /// The transcript keeps at least this much height.
    static let transcriptMinimum: Double = 120
    static let step: Double = 10

    /// The height to use: the saved one, clamped to the minimum and to `maximum` (which can shrink it for the
    /// moment without changing what is saved).
    static func effective(saved: Double, maximum: Double) -> Double {
        let upper = max(minimum, maximum)
        guard saved.isFinite else { return min(defaultHeight, upper) }
        return min(max(saved, minimum), upper)
    }
}

/// The composer's message box: a plain-text `NSTextView` in a scroll view whose scroller appears only while the
/// text overflows. Return sends (nothing while a run is in progress), Shift+Return and Option+Return insert a
/// newline, ⌘Return sends.
struct ComposerTextView: NSViewRepresentable {
    @Binding var text: String
    var placeholder: String
    var isRunning: Bool
    var onSend: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> ComposerScrollView {
        let scroll = ComposerScrollView()
        scroll.drawsBackground = false
        scroll.borderType = .noBorder
        scroll.hasVerticalScroller = true
        scroll.hasHorizontalScroller = false
        scroll.autohidesScrollers = true
        let tv = ComposerNSTextView(frame: .zero)
        tv.isRichText = false
        tv.importsGraphics = false
        tv.allowsUndo = true
        tv.font = .preferredFont(forTextStyle: .body)
        tv.textColor = .labelColor
        tv.drawsBackground = false
        tv.isAutomaticQuoteSubstitutionEnabled = false
        tv.isAutomaticDashSubstitutionEnabled = false
        tv.isAutomaticTextReplacementEnabled = false
        tv.isVerticallyResizable = true
        tv.isHorizontallyResizable = false
        tv.autoresizingMask = [.width]
        tv.textContainer?.widthTracksTextView = true
        tv.textContainer?.containerSize = NSSize(width: 0, height: CGFloat.greatestFiniteMagnitude)
        tv.minSize = .zero
        tv.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        tv.textContainerInset = NSSize(width: 0, height: 4)
        tv.placeholder = placeholder
        tv.string = text
        tv.delegate = context.coordinator
        tv.setAccessibilityIdentifier("composer")
        tv.setAccessibilityLabel("Custom instructions")
        tv.setAccessibilityPlaceholderValue(placeholder)
        scroll.documentView = tv
        return scroll
    }

    func updateNSView(_ scroll: ComposerScrollView, context: Context) {
        context.coordinator.parent = self
        guard let tv = scroll.documentView as? ComposerNSTextView else { return }
        if tv.string != text {
            tv.string = text
            tv.setSelectedRange(NSRange(location: (text as NSString).length, length: 0))
        }
        if tv.placeholder != placeholder {
            tv.placeholder = placeholder
            tv.needsDisplay = true
        }
    }

    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: ComposerTextView
        init(_ parent: ComposerTextView) { self.parent = parent }

        func textDidChange(_ notification: Notification) {
            guard let tv = notification.object as? NSTextView else { return }
            parent.text = tv.string
        }

        func textView(_ textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            switch selector {
            case #selector(NSResponder.insertNewline(_:)):
                let flags = NSApp.currentEvent?.modifierFlags.intersection(.deviceIndependentFlagsMask) ?? []
                if flags.contains(.shift) || flags.contains(.option) {
                    textView.insertNewlineIgnoringFieldEditor(nil)
                    return true
                }
                if !parent.isRunning { parent.onSend() }
                return true
            case #selector(NSResponder.insertNewlineIgnoringFieldEditor(_:)):
                // Option+Return always inserts a newline (the default handling).
                return false
            default:
                return false
            }
        }
    }
}

/// Keeps the text view at least as tall as the visible area, so a click anywhere in the box focuses it and the
/// box's accessibility frame is the box itself.
final class ComposerScrollView: NSScrollView {
    override func tile() {
        super.tile()
        if let tv = documentView as? NSTextView {
            let h = contentSize.height
            if tv.minSize.height != h {
                tv.minSize = NSSize(width: 0, height: h)
                tv.sizeToFit()
            }
        }
    }
}

/// An `NSTextView` that draws a placeholder in its top-left corner while it is empty.
final class ComposerNSTextView: NSTextView {
    var placeholder = ""

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        guard string.isEmpty, !placeholder.isEmpty else { return }
        let attrs: [NSAttributedString.Key: Any] = [.foregroundColor: NSColor.placeholderTextColor, .font: font ?? NSFont.preferredFont(forTextStyle: .body)]
        let x = textContainerInset.width + (textContainer?.lineFragmentPadding ?? 5)
        let rect = NSRect(x: x, y: textContainerInset.height, width: bounds.width - x * 2, height: bounds.height - textContainerInset.height)
        (placeholder as NSString).draw(with: rect, options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine], attributes: attrs)
    }

    override func didChangeText() {
        super.didChangeText()
        needsDisplay = true
    }
}

/// The 6 pt splitter between the transcript and the composer: a 1 px divider line, the up-down resize cursor,
/// drag to resize, double-click to reset, and Up/Down arrows (or VoiceOver increment/decrement) in 10 pt steps.
/// The mouse, keyboard and accessibility handling live in an AppKit view.
struct ComposerSplitter: View {
    /// The saved height (written when a drag ends).
    @Binding var saved: Double
    /// The live height while dragging (nil when not dragging).
    @Binding var live: Double?
    /// The largest height that still leaves the transcript its minimum.
    let maximum: Double

    private var current: Double { live ?? ComposerHeight.effective(saved: saved, maximum: maximum) }

    var body: some View {
        SplitterHandle(
            value: current,
            onBegin: { current },
            onDrag: { start, dy in live = ComposerHeight.effective(saved: start + dy, maximum: maximum) },
            onEnd: {
                if let live { saved = live }
                live = nil
            },
            onDoubleClick: { saved = ComposerHeight.defaultHeight },
            onStep: { saved = ComposerHeight.effective(saved: current + $0 * ComposerHeight.step, maximum: maximum) }
        )
        .frame(height: 6)
        .frame(maxWidth: .infinity)
    }
}

struct SplitterHandle: NSViewRepresentable {
    var value: Double
    var onBegin: () -> Double
    var onDrag: (_ start: Double, _ dy: Double) -> Void
    var onEnd: () -> Void
    var onDoubleClick: () -> Void
    /// +1 or -1: Up/Down arrows while focused, or VoiceOver increment/decrement.
    var onStep: (Double) -> Void

    func makeNSView(context: Context) -> SplitterHandleView {
        let v = SplitterHandleView()
        v.handle = self
        v.setAccessibilityElement(true)
        v.setAccessibilityRole(.splitter)
        v.setAccessibilityLabel("Resize message box")
        v.setAccessibilityIdentifier("composerSplitter")
        v.setAccessibilityOrientation(.horizontal)
        return v
    }

    func updateNSView(_ v: SplitterHandleView, context: Context) {
        v.handle = self
        v.setAccessibilityValue("\(Int(value.rounded())) points")
        v.needsDisplay = true
    }
}

final class SplitterHandleView: NSView {
    var handle: SplitterHandle?
    private var start: Double = 0
    private var startY: CGFloat = 0

    override var isFlipped: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func resetCursorRects() { addCursorRect(bounds, cursor: .resizeUpDown) }
    override func hitTest(_ point: NSPoint) -> NSView? { frame.contains(point) ? self : nil }

    override var acceptsFirstResponder: Bool { true }
    override var canBecomeKeyView: Bool { true }
    override func becomeFirstResponder() -> Bool { needsDisplay = true; return true }
    override func resignFirstResponder() -> Bool { needsDisplay = true; return true }

    override func keyDown(with event: NSEvent) {
        switch event.specialKey {
        case .upArrow?: handle?.onStep(1)
        case .downArrow?: handle?.onStep(-1)
        default: super.keyDown(with: event)
        }
    }

    override func accessibilityPerformIncrement() -> Bool { handle?.onStep(1); return true }
    override func accessibilityPerformDecrement() -> Bool { handle?.onStep(-1); return true }

    override func draw(_ dirtyRect: NSRect) {
        (window?.firstResponder === self ? NSColor.controlAccentColor : NSColor.separatorColor).setFill()
        NSRect(x: 0, y: floor(bounds.midY), width: bounds.width, height: 1).fill()
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        if event.clickCount >= 2 {
            handle?.onDoubleClick()
            return
        }
        start = handle?.onBegin() ?? 0
        startY = event.locationInWindow.y
    }

    override func mouseDragged(with event: NSEvent) {
        // Window coordinates grow upwards, so moving up makes the box taller.
        handle?.onDrag(start, Double(event.locationInWindow.y - startY))
    }

    override func mouseUp(with event: NSEvent) {
        if event.clickCount < 2 { handle?.onEnd() }
    }
}
