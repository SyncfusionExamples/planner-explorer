import Testing
import Foundation
@testable import MarkdownCore

@Suite struct HTMLMarkdownTests {
    let png1x1 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="

    @Test func teamsStyleClipboard() {
        // The shape Teams puts on the clipboard: spans around nested lists, &nbsp; paragraphs, data: images.
        let html = """
        <meta charset='utf-8'><span><span><span><ul><li>Agenda
        <ul><li>First point</li><li>Second&nbsp;point</li></ul></li></ul><p>&nbsp;</p><p><strong>Section A:</strong></p>\
        <p>&nbsp;</p><img alt="image" itemtype="http://schema.skype.com/AMSImage" target-src="blob:https://teams.example/1" \
        src="data:image/png;base64,\(png1x1)"><p>&nbsp;</p><ul><li>See this <img alt="image" src="data:image/png;base64,\(png1x1)"></li>\
        <li>Link -<a href="https://example.com/t/1" title="x" target="_blank">https://example.com/t/1</a></li>\
        <li>Q&amp;A <a href="https://example.com/r?a=1&amp;b=2">report</a></li></ul></span></span></span>
        """
        let r = HTMLMarkdown.convert(html)
        #expect(r.images.count == 2)
        #expect(r.images.allSatisfy { $0.src.hasPrefix("data:image/png") })
        let expected = """
        - Agenda
            - First point
            - Second point

        **Section A:**

        \(HTMLMarkdown.placeholder(0))

        - See this \(HTMLMarkdown.placeholder(1))
        - Link -https://example.com/t/1
        - Q&A [report](https://example.com/r?a=1&b=2)
        """
        #expect(r.markdown == expected, "\(r.markdown)")
        let filled = HTMLMarkdown.fill(r.markdown, with: ["![a.png](assets/a.png)", "![b.png](assets/b.png)"])
        #expect(filled.contains("\n\n![a.png](assets/a.png)\n\n") && filled.contains("See this ![b.png](assets/b.png)"))
    }

    @Test func blocksAndInline() {
        let html = "<html><head><style>p{}</style></head><body><!--StartFragment--><h2>Title <em>here</em></h2>" +
            "<p>One<br>two <b> bold </b>and <code>x`y</code></p><ol start=\"3\"><li>a</li><li><p>b</p><p>more</p></li></ol>" +
            "<blockquote><p>quoted</p></blockquote><pre>let a = 1\n  b</pre><hr><p>&lt;tag&gt; &#169; &#x1F600;</p><!--EndFragment--></body></html>"
        let md = HTMLMarkdown.convert(html).markdown
        let expected = """
        ## Title *here*

        One
        two **bold** and `` x`y ``

        3. a
        4. b

            more

        > quoted

        ```
        let a = 1
          b
        ```

        ---

        <tag> © 😀
        """
        #expect(md == expected, "\(md)")
    }

    @Test func tablesAndSkippedContent() {
        let html = "<table><tr><th>Name</th><th>N</th></tr><tr><td>a|b</td><td>1</td></tr></table><script>alert(1)</script><p>after</p>"
        let md = HTMLMarkdown.convert(html).markdown
        #expect(md.hasPrefix("| Name") && md.contains("a\\|b") && md.hasSuffix("after") && !md.contains("alert"), "\(md)")
        let cells = HTMLMarkdown.convert("<table><tr><th>Q</th></tr><tr><td><p>One</p><p>Two<br>Three</p></td></tr></table>").markdown
        #expect(cells.contains("One<br>Two<br>Three"), "\(cells)")
    }

    @Test func detectionAndDataURLs() {
        #expect(HTMLMarkdown.hasImages("<p>x</p><IMG alt='' SRC=\"data:image/png;base64,AA\">"))
        #expect(!HTMLMarkdown.hasImages("<p>no images</p>"))
        let d = HTMLMarkdown.decodeDataURL("data:image/png;base64,\(png1x1)")
        #expect(d?.ext == "png" && d.map { ImageIngest.sniff($0.data) != nil } == true)
        #expect(HTMLMarkdown.decodeDataURL("data:image/jpeg;base64,/9j/")?.ext == "jpg")
        #expect(HTMLMarkdown.decodeDataURL("data:text/plain;base64,aGk=") == nil)
        #expect(HTMLMarkdown.decodeDataURL("blob:https://x/1") == nil)
    }
}

@Suite struct HTMLTableCellTests {
    @Test func paragraphsInCellsStayApart() {
        let html = "<table><tr><th>Question</th><th>Response</th></tr><tr><td><p>Your vision:</p><p>6 months</p><p>1&nbsp;year</p>" +
            "<p>&nbsp;</p></td><td>a | b<br>c</td></tr></table>"
        let rows = HTMLTableParser.rows(from: html)
        #expect(rows == [["Question", "Response"], ["Your vision:<br>6 months<br>1 year", "a \\| b<br>c"]], "\(String(describing: rows))")
    }
}

@Suite struct HTMLListPasteTests {
    @Test func nestedListsAsMarkdown() {
        // Loop/Fluid-style HTML: a nested list sits directly inside the outer list, between its items.
        let html = """
        <h2>Plan</h2><ul><li><span>First</span></li><li>Second</li><ol><li>Step one</li><li>Step two</li><ul><li>Detail</li></ul><li>Step three</li></ol><li>Third</li></ul>
        """
        #expect(HTMLMarkdown.hasLists(html) && !HTMLMarkdown.hasImages(html))
        let md = HTMLMarkdown.convert(html).markdown
        let lines = md.components(separatedBy: "\n").filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
        #expect(lines == ["## Plan", "- First", "- Second", "    1. Step one", "    2. Step two", "        - Detail", "    3. Step three", "- Third"], "\(lines)")
        // Properly nested lists too.
        let proper = HTMLMarkdown.convert("<ol><li>A<ul><li>a1</li></ul></li><li>B</li></ol>").markdown
        #expect(proper.components(separatedBy: "\n").filter { !$0.isEmpty } == ["1. A", "    - a1", "2. B"], "\(proper)")
        #expect(!HTMLMarkdown.hasLists("<p>No lists</p>"))
    }
}
