import Testing
import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers
@testable import MarkdownCore

/// Encodes a solid-colour image of the given size.
private func makeImage(_ w: Int, _ h: Int, type: UTType = .png) -> Data {
    let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                        space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.setFillColor(CGColor(red: 0.2, green: 0.5, blue: 0.9, alpha: 1))
    ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
    let out = NSMutableData()
    let dest = CGImageDestinationCreateWithData(out, type.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, ctx.makeImage()!, nil)
    CGImageDestinationFinalize(dest)
    return out as Data
}

private func tempDir() -> URL {
    let u = FileManager.default.temporaryDirectory.appendingPathComponent("img-tests-\(UUID().uuidString)", isDirectory: true)
    try! FileManager.default.createDirectory(at: u, withIntermediateDirectories: true)
    return u
}

@Suite struct ImageIngestTests {
    // 6: the same PNG twice gives one file.
    @Test func samePNGStoredOnce() throws {
        let dir = tempDir()
        let img = try ImageIngest.prepare(makeImage(4, 4), sourceName: "a.png", convertToPNG: true)
        let a = try ImageStore.store(img, noteDirectory: dir, folder: "assets", naming: .hash)
        let b = try ImageStore.store(img, noteDirectory: dir, folder: "assets", naming: .hash)
        #expect(a == b)
        #expect(a.lastPathComponent == "\(img.sha256).png")
        #expect(try FileManager.default.contentsOfDirectory(atPath: dir.appendingPathComponent("assets").path).count == 1)
    }

    @Test func readableNamesReuseIdenticalContent() throws {
        let dir = tempDir()
        let png = makeImage(4, 4)
        let first = try ImageStore.store(ImageIngest.prepare(png, sourceName: "Shot One.png", convertToPNG: true),
                                         noteDirectory: dir, folder: "assets", naming: .original(normalize: true))
        #expect(first.lastPathComponent == "shot-one.png")
        // Same bytes under another name: reuse the existing file.
        let again = try ImageStore.store(ImageIngest.prepare(png, sourceName: "pasted-image.png", convertToPNG: true),
                                         noteDirectory: dir, folder: "assets", naming: .original(normalize: true))
        #expect(again == first)
        // Different bytes with a clashing name get a suffix.
        let other = try ImageStore.store(ImageIngest.prepare(makeImage(5, 5), sourceName: "Shot One.png", convertToPNG: true),
                                         noteDirectory: dir, folder: "assets", naming: .original(normalize: true))
        #expect(other.lastPathComponent == "shot-one-1.png")
    }

    // 7 and 8.
    @Test func largeJPEGConvertedOrKept() throws {
        let jpeg = makeImage(6000, 3000, type: .jpeg)
        let png = try ImageIngest.prepare(jpeg, sourceName: "holiday.JPG", convertToPNG: true)
        #expect(png.ext == "png" && png.mime == "image/png" && png.filename == "holiday.png")
        #expect(png.width == 4096 && png.height == 2048)
        let header = try ImageIngest.inspect(png.data)
        #expect(header.type == .png && header.width == 4096)
        let dir = tempDir()
        #expect(try ImageStore.store(png, noteDirectory: dir, folder: "assets", naming: .hash).lastPathComponent == "\(png.sha256).png")

        let kept = try ImageIngest.prepare(jpeg, sourceName: "holiday.JPG", convertToPNG: false)
        #expect(kept.data == jpeg && kept.ext == "jpeg" && kept.mime == "image/jpeg" && kept.filename == "holiday.jpeg")
        #expect(try ImageStore.store(kept, noteDirectory: dir, folder: "assets", naming: .hash).lastPathComponent == "\(kept.sha256).jpeg")
        #expect(png.sha256 != kept.sha256)
    }

    @Test func smallImagesAreNotUpscaled() throws {
        let img = try ImageIngest.prepare(makeImage(40, 10, type: .jpeg), sourceName: "x.jpg", convertToPNG: true)
        #expect(img.width == 40 && img.height == 10)
    }

    // 9 and 10.
    @Test func rejectsNonImagesAndHugeDimensions() throws {
        #expect(throws: ImageIngestError.invalid) { try ImageIngest.prepare(Data("hello".utf8), sourceName: "x.png", convertToPNG: true) }
        #expect(throws: ImageIngestError.invalid) { try ImageIngest.prepare(makeImage(20_000, 10), sourceName: "wide.png", convertToPNG: false) }
        #expect(ImageIngest.sniff(Data("hello".utf8)) == nil)
        #expect(ImageIngest.sniff(makeImage(2, 2))?.mime == "image/png")
    }

    @Test func sizeLimits() {
        #expect(ImageLimits.maxInput(converting: true) == 100 * 1024 * 1024)
        #expect(ImageLimits.maxInput(converting: false) == 20 * 1024 * 1024)
        let big = Data(count: ImageLimits.maxStored + 1)
        #expect(throws: ImageIngestError.tooLarge) { try ImageIngest.prepare(big, sourceName: "x.png", convertToPNG: false) }
    }

    @Test func svgIsKeptAsIs() throws {
        let svg = Data(#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>"#.utf8)
        let img = try ImageIngest.prepare(svg, sourceName: "icon.svg", convertToPNG: true)
        #expect(img.data == svg && img.ext == "svg" && img.mime == "image/svg+xml")
    }

    @Test func storedFilenames() {
        #expect(ImageIngest.storedFilename("holiday.HEIC", ext: "png") == "holiday.png")
        #expect(ImageIngest.storedFilename("/tmp/a/b.jpg", ext: "jpeg") == "b.jpeg")
        #expect(ImageIngest.storedFilename("..", ext: "png") == "attachment.png")
        #expect(ImageIngest.storedFilename("", ext: "png") == "attachment.png")
        #expect(ImageIngest.storedFilename("a\u{7}b.png", ext: "png") == "ab.png")
        let long = ImageIngest.storedFilename(String(repeating: "x", count: 300) + ".png", ext: "png")
        #expect(long == String(repeating: "x", count: 160) + ".png")
    }

    @Test func hashNames() {
        #expect(ImageIngest.isHashName(String(repeating: "a", count: 64) + ".png"))
        #expect(!ImageIngest.isHashName(String(repeating: "A", count: 64) + ".png"))
        #expect(!ImageIngest.isHashName("../" + String(repeating: "a", count: 61) + ".png"))
        #expect(ImageIngest.sha256(Data("test".utf8)) == "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08")
    }

    // 12 and 13: the folder is created, nested paths work.
    @Test func imageFolderCreated() throws {
        let dir = tempDir()
        let img = try ImageIngest.prepare(makeImage(4, 4), sourceName: "a.png", convertToPNG: true)
        let f = try ImageStore.store(img, noteDirectory: dir, folder: "media/images", naming: .hash)
        #expect(f.deletingLastPathComponent().path.hasSuffix("media/images"))
    }

    // 14.
    @Test func imageFolderValidation() {
        #expect(ImageFolder.validated(" assets ") == "assets")
        #expect(ImageFolder.validated("media/images/") == "media/images")
        for bad in ["", "  ", "../shared", "/tmp", "a/../b", "./x", "~/x", "a\tb"] {
            #expect(ImageFolder.validated(bad) == nil, "\(bad)")
            #expect(ImageFolder.resolve(bad) == "assets")
        }
    }
}

@Suite struct ImageReferenceTests {
    // 16.
    @Test func referenceBlock() {
        #expect(ImageReference.block(filename: "shot.png", path: "assets/H.png", style: .urlEncoded) == "\n![shot.png](assets/H.png)\n")
        #expect(ImageReference.block(filename: "a]b.png", path: "assets/my pic.png", style: .urlEncoded) == "\n![ab.png](assets/my%20pic.png)\n")
        #expect(ImageReference.block(filename: "x.png", path: "assets/my pic.png", style: .angleBrackets) == "\n![x.png](<assets/my pic.png>)\n")
    }

    @Test func linkTemplate() {
        #expect(ImageReference.linkTemplate(selection: "") == ("![](https://)", NSRange(location: 2, length: 0)))
        let t = ImageReference.linkTemplate(selection: "Logo")
        #expect(t.text == "![Logo](https://)")
        #expect((t.text as NSString).substring(with: t.selection) == "https://")
    }

    // 20.
    @Test func removeSkipsCodeAndOtherImages() {
        let text = "Café 🐈 ![Café 🐈](assets/H.png \"title\")\n`![x](assets/H.png)`\n![Keep](assets/K.png)"
        #expect(ImageReferenceScanner.removingReferences(to: "assets/H.png", in: text)
                == "Café 🐈 \n`![x](assets/H.png)`\n![Keep](assets/K.png)")
    }

    @Test func scannerSkipsFencedAndIndentedCode() {
        let text = """
        ![a](a.png)

        ```
        ![b](b.png)
        ```

            ![c](c.png)

        Text <img src="d%20e.png" alt="D" width="30"> and ![f](<f g.png>) and \\![h](h.png)
        ``code ` ![i](i.png)`` ![j](j(1).png)
        """
        let m = ImageReferenceScanner.matches(in: text)
        #expect(m.map(\.path) == ["a.png", "d e.png", "f g.png", "j(1).png"])
        #expect(m[1].isHTML && m[1].alt == "D")
        #expect((text as NSString).substring(with: m[2].destinationRange) == "<f g.png>")
    }
}

@Suite struct ImageSourceTests {
    // 3 and 4.
    @Test func livePhotos() throws {
        let dir = tempDir()
        let fm = FileManager.default
        let pvt = dir.appendingPathComponent("photo.pvt", isDirectory: true)
        try fm.createDirectory(at: pvt, withIntermediateDirectories: true)
        for n in ["still.jpg", "motion.mov"] { fm.createFile(atPath: pvt.appendingPathComponent(n).path, contents: Data()) }
        #expect(ImageSources.files(from: [pvt]).map(\.lastPathComponent) == ["still.jpg"])
        let pair = [dir.appendingPathComponent("IMG_1.jpg"), dir.appendingPathComponent("IMG_1.mov"), dir.appendingPathComponent("other.mov")]
        #expect(ImageSources.files(from: pair).map(\.lastPathComponent) == ["IMG_1.jpg", "other.mov"])
    }
}

@Suite struct PreviewImagePathTests {
    // 21–23.
    @Test func relativePaths() {
        #expect(PreviewImagePath.relativeToNotes("assets/H.png", noteFolder: "") == "assets/H.png")
        #expect(PreviewImagePath.relativeToNotes("assets/my%20pic.png", noteFolder: "sub") == "sub/assets/my pic.png")
        #expect(PreviewImagePath.relativeToNotes("<assets/my pic.png>", noteFolder: "") == "assets/my pic.png")
        #expect(PreviewImagePath.relativeToNotes("../img/a.png", noteFolder: "sub") == "img/a.png")
        for bad in ["https://example.com/x.png", "/Users/me/x.png", "file:///Users/me/x.png", "data:image/png;base64,AA",
                    "../x.png", "a.png?x=1", "a.png#f", "", "C:x.png"] {
            #expect(PreviewImagePath.relativeToNotes(bad, noteFolder: "") == nil, "\(bad)")
        }
    }

    // 24.
    @Test func symlinksOutsideAreRejected() throws {
        let root = tempDir(), outside = tempDir()
        let fm = FileManager.default
        fm.createFile(atPath: outside.appendingPathComponent("secret.png").path, contents: Data([1]))
        try fm.createDirectory(at: root.appendingPathComponent("assets"), withIntermediateDirectories: true)
        try fm.createSymbolicLink(at: root.appendingPathComponent("assets/link.png"), withDestinationURL: outside.appendingPathComponent("secret.png"))
        fm.createFile(atPath: root.appendingPathComponent("assets/ok.png").path, contents: Data([1]))
        #expect(PreviewImagePath.resolve("assets/link.png", notesFolder: root) == nil)
        #expect(PreviewImagePath.resolve("assets/ok.png", notesFolder: root) != nil)
        #expect(PreviewImagePath.resolve("../x.png", notesFolder: root) == nil)
    }

    @Test func encoding() {
        #expect(PreviewImagePath.encoded("sub/my pic#1.png") == "sub/my%20pic%231.png")
    }
}
