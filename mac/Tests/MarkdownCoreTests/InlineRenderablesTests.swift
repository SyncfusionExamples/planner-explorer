import Testing
import Foundation
@testable import MarkdownCore

@Suite struct InlineRenderablesTests {
    func find(_ text: String) -> [InlineRenderable] { InlineRenderables.find(in: text, scan: BlockScanner.scan(text)) }

    @Test func imagesMermaidAndMath() {
        let text = """
        # Title
        ![shot.png](assets/abc.png) and ![two](<assets/my file.png> "t")
        `![not](code.png)`
        <img src="assets/x.png" alt="X" width="200">
        ```mermaid
        graph TD
          A-->B
        ```
        ```swift
        let s = "![no](no.png)"
        ```
        $$
        a^2 + b^2
        = c^2
        $$
        Inline $x$ stays text. $$E=mc^2$$
        $$\\frac{1}{2}$$
        """
        let r = find(text)
        #expect(r.map(\.kind) == [
            .image(path: "assets/abc.png", alt: "shot.png"),
            .image(path: "assets/my file.png", alt: "two"),
            .image(path: "assets/x.png", alt: "X"),
            .mermaid(source: "graph TD\n  A-->B"),
            .math(source: "a^2 + b^2\n= c^2"),
            .math(source: "\\frac{1}{2}"),
        ])
        #expect(r.map(\.lines) == [1...1, 1...1, 3...3, 4...7, 11...14, 16...16])
        #expect(r[3].anchorLine == 7)
    }

    @Test func unfinishedBlocksAreSkipped() {
        #expect(find("```mermaid\ngraph TD\n").isEmpty)
        #expect(find("$$\na+b\n").isEmpty)
        #expect(find("```mermaid\n```").isEmpty)
        #expect(find("---\nimage: ![x](a.png)\n---\ntext").isEmpty)
    }
}
