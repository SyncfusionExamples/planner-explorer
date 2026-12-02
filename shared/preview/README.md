# Preview page

The Markdown preview shared by the macOS app (WKWebView), the Windows app (WebView2) and the terminal app's
"open preview in browser". `index.html` loads `preview.js`, which exposes `MD.render({ text, theme, noteFolder,
assetBase, scrollLine, ... })` and posts `task`, `link`, `image`, `copyImage`, `scroll`, `ready` and `rendered`
messages to the host. `inline.html` renders one Mermaid diagram or formula for the Mac editor's inline display.

Libraries in `vendor/` are pinned; each has its license file next to it. See `THIRD_PARTY_LICENSES.md`.
