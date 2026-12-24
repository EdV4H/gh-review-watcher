import XCTest

@testable import GhrwKit

final class MarkdownTests: XCTestCase {
    func testSplitsAUsualDescription() {
        let source = """
        <!-- テンプレートの説明
        ここは出さない -->
        ## 背景
        1 行目
        2 行目

        - [x] 直した
        - [ ] 残り
          続き
          - 中
        1. 手順

        ---
        > 引用
        > 続き
        """
        XCTAssertEqual(Markdown.blocks(source), [
            .heading(level: 2, text: "背景"),
            .paragraph("1 行目\n2 行目"),
            .item(indent: 0, marker: "☑", text: "直した"),
            .item(indent: 0, marker: "☐", text: "残り\n続き"),
            .item(indent: 1, marker: "•", text: "中"),
            .item(indent: 0, marker: "1.", text: "手順"),
            .rule,
            .quote("引用\n続き"),
        ])
    }

    func testKeepsCodeAsItIs() {
        XCTAssertEqual(Markdown.blocks("```swift\n# not a heading\n  <!-- kept -->\n```\nafter"),
                       [.code("# not a heading\n  <!-- kept -->"), .paragraph("after")])
        XCTAssertEqual(Markdown.blocks("```\nopen"), [.code("open")])
        XCTAssertEqual(Markdown.blocks("use `<div>` here"), [.paragraph("use `<div>` here")])
    }

    func testReadsTables() {
        XCTAssertEqual(Markdown.blocks("| 前 | 後 |\r\n|---|:-:|\r\n| a | |"),
                       [.table([["前", "後"], ["a", ""]])])
    }

    func testImagesAndTags() {
        XCTAssertEqual(Markdown.blocks("![画面](https://e.com/a.png)"),
                       [.paragraph("[画像: 画面](https://e.com/a.png)")])
        XCTAssertEqual(Markdown.blocks(#"<img width="300" alt="x" src="https://e.com/a.png" />"#),
                       [.paragraph("[画像](https://e.com/a.png)")])
        XCTAssertEqual(Markdown.blocks("<details><summary>詳細</summary>\n中身\n</details>"),
                       [.paragraph("詳細\n中身")])
    }

    func testBareURLsBecomeLinks() {
        XCTAssertEqual(Markdown.blocks("参照: https://e.com/1。以上"),
                       [.paragraph("参照: <https://e.com/1>。以上")])
        XCTAssertEqual(Markdown.blocks("[題](https://e.com/1)"), [.paragraph("[題](https://e.com/1)")])
        let s = Markdown.inline("<https://e.com/1>")
        XCTAssertEqual(s.runs.compactMap { $0.link }, [URL(string: "https://e.com/1")!])
    }

    func testOnlyWebLinksStayClickable() {
        let s = Markdown.inline("**太字** [web](https://e.com) [file](file:///etc/hosts) [rel](docs/a.md)")
        XCTAssertEqual(String(s.characters), "太字 web file rel")
        XCTAssertEqual(s.runs.compactMap { $0.link }, [URL(string: "https://e.com")!])
    }

    func testEmpty() {
        XCTAssertEqual(Markdown.blocks(""), [])
        XCTAssertEqual(Markdown.blocks("<!-- only a comment -->\n"), [])
    }
}
