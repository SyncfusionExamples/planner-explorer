import Testing
import Foundation
@testable import MarkdownCore

@Suite struct LinkFinderTests {
    func at(_ line: String, _ marker: String) -> LinkFinder.Link? {
        let o = (line as NSString).range(of: marker).location
        return LinkFinder.link(in: line, at: o)
    }

    @Test func markdownLinks() {
        let line = "See [the docs](https://example.com/a_(b)) and ![pic](assets/x.png) or [rel](notes/other.md)."
        #expect(at(line, "docs")?.target == "https://example.com/a_(b)")
        #expect(at(line, "](https")?.target == "https://example.com/a_(b)")
        #expect(at(line, "pic") == LinkFinder.Link(target: "assets/x.png", range: (line as NSString).range(of: "![pic](assets/x.png)"), isImage: true))
        #expect(at(line, "rel")?.target == "notes/other.md")
        #expect(at(line, "See") == nil)
    }

    @Test func bareAndAngleURLs() {
        let line = "Ticket -https://desk.example.com/t/295655, and <https://a.example/x y> www.example.org/page. Mail mailto:a@b.co!"
        #expect(at(line, "desk")?.target == "https://desk.example.com/t/295655")
        #expect(at(line, "295655")?.target == "https://desk.example.com/t/295655")
        #expect(at(line, ", and") == nil)
        #expect(at(line, "a.example")?.target == "https://a.example/x")   // a space ends the URL
        #expect(at(line, "www.")?.target == "https://www.example.org/page")
        #expect(at(line, "a@b")?.target == "mailto:a@b.co")
        #expect(at("(see https://x.example/a)", "x.example")?.target == "https://x.example/a")
        #expect(at("https://x.example/wiki/Foo_(bar)", "Foo")?.target == "https://x.example/wiki/Foo_(bar)")
    }

    @Test func externalURLs() {
        #expect(LinkFinder.externalURL("https://example.com/a b") != nil)
        #expect(LinkFinder.externalURL("MAILTO:a@b.co") != nil)
        #expect(LinkFinder.externalURL("assets/x.png") == nil)
    }
}
