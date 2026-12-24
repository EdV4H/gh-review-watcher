import Foundation

/// The parts of a PR description, as far as the app draws them. This covers
/// what descriptions usually hold, not all of Markdown.
public enum MarkdownBlock: Equatable {
    case heading(level: Int, text: String)
    case paragraph(String)
    /// `marker` is what to draw in front: `•`, `1.`, `☐` or `☑`.
    case item(indent: Int, marker: String, text: String)
    case quote(String)
    case code(String)
    /// The first row is the header.
    case table([[String]])
    case rule
}

public enum Markdown {
    /// Split `source` into blocks. HTML comments (what PR templates are full
    /// of) are dropped, and images become links.
    public static func blocks(_ source: String) -> [MarkdownBlock] {
        var out: [MarkdownBlock] = []
        var paragraph: [String] = []
        var fence: (mark: String, lines: [String])?
        var inComment = false
        /// The last block is a list item that indented lines still belong to.
        var itemOpen = false

        func flush() {
            let text = paragraph.joined(separator: "\n")
            if !text.isEmpty { out.append(.paragraph(text)) }
            paragraph = []
        }

        let normalized = source.replacingOccurrences(of: "\r\n", with: "\n")
        for raw in normalized.components(separatedBy: "\n") {
            if var open = fence {
                if raw.trimmingCharacters(in: .whitespaces).hasPrefix(open.mark) {
                    out.append(.code(open.lines.joined(separator: "\n")))
                    fence = nil
                } else {
                    open.lines.append(raw)
                    fence = open
                }
                continue
            }

            let hadText = !raw.trimmingCharacters(in: .whitespaces).isEmpty
            let line = withoutHTML(withoutComments(raw, inComment: &inComment))
            let text = line.trimmingCharacters(in: .whitespaces)
            if text.isEmpty {
                // A line that held only a comment or tags is not a blank line.
                if !hadText {
                    flush()
                    itemOpen = false
                }
                continue
            }

            if text.hasPrefix("```") || text.hasPrefix("~~~") {
                flush()
                itemOpen = false
                fence = (String(text.prefix(3)), [])
            } else if let title = heading(text) {
                flush()
                itemOpen = false
                out.append(title)
            } else if isRule(text) {
                flush()
                itemOpen = false
                out.append(.rule)
            } else if text.hasPrefix(">") {
                flush()
                itemOpen = false
                let quoted = text.dropFirst().trimmingCharacters(in: .whitespaces)
                if case .quote(let before)? = out.last {
                    out[out.count - 1] = .quote(before + "\n" + quoted)
                } else {
                    out.append(.quote(quoted))
                }
            } else if text.hasPrefix("|") {
                flush()
                itemOpen = false
                let row = cells(text)
                if case .table(let rows)? = out.last {
                    if !isSeparator(row) { out[out.count - 1] = .table(rows + [row]) }
                } else {
                    out.append(.table([row]))
                }
            } else if let entry = item(line) {
                flush()
                out.append(entry)
                itemOpen = true
            } else if itemOpen, line.first == " " || line.first == "\t",
                      case .item(let indent, let marker, let before)? = out.last {
                out[out.count - 1] = .item(indent: indent, marker: marker, text: before + "\n" + text)
            } else {
                itemOpen = false
                paragraph.append(text)
            }
        }
        // An unclosed fence runs to the end, as on GitHub.
        if let open = fence { out.append(.code(open.lines.joined(separator: "\n"))) }
        flush()
        return out
    }

    /// Bold, code, links and so on inside one block. Descriptions are written
    /// by other people, so only web links stay clickable.
    public static func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace)
        guard var s = try? AttributedString(markdown: text, options: options) else {
            return AttributedString(text)
        }
        let others = s.runs.filter { run in
            guard let link = run.link else { return false }
            return !["http", "https"].contains(link.scheme?.lowercased() ?? "")
        }.map { $0.range }
        for range in others { s[range].link = nil }
        return s
    }

    // MARK: - Lines

    private static func heading(_ text: String) -> MarkdownBlock? {
        let level = text.prefix { $0 == "#" }.count
        guard (1...6).contains(level), text.dropFirst(level).first == " " else { return nil }
        return .heading(level: level, text: text.dropFirst(level).trimmingCharacters(in: .whitespaces))
    }

    private static func isRule(_ text: String) -> Bool {
        let marks = text.filter { $0 != " " }
        return marks.count >= 3 && ["-", "*", "_"].contains { mark in marks.allSatisfy { $0 == mark } }
    }

    private static func item(_ line: String) -> MarkdownBlock? {
        var width = 0
        for c in line {
            if c == " " { width += 1 } else if c == "\t" { width += 4 } else { break }
        }
        let text = line.trimmingCharacters(in: .whitespaces)
        let head = text.prefix { $0 != " " }
        var body = text.dropFirst(head.count).trimmingCharacters(in: .whitespaces)
        guard head.count < text.count else { return nil }

        var marker: String
        if ["-", "*", "+"].contains(String(head)) {
            marker = "•"
        } else if let last = head.last, last == "." || last == ")", head.count > 1,
                  head.dropLast().allSatisfy({ $0.isASCII && $0.isNumber }) {
            marker = String(head)
        } else {
            return nil
        }
        for (box, mark) in [("[ ] ", "☐"), ("[x] ", "☑"), ("[X] ", "☑")] where body.hasPrefix(box) {
            marker = mark
            body = String(body.dropFirst(box.count))
        }
        return .item(indent: min(width / 2, 4), marker: marker, text: body)
    }

    private static func cells(_ text: String) -> [String] {
        var inner = text.dropFirst()
        if inner.last == "|" { inner = inner.dropLast() }
        return inner.split(separator: "|", omittingEmptySubsequences: false)
            .map { $0.trimmingCharacters(in: .whitespaces) }
    }

    /// The `|---|:--:|` line under a table's header.
    private static func isSeparator(_ row: [String]) -> Bool {
        row.allSatisfy { !$0.isEmpty && $0.allSatisfy { $0 == "-" || $0 == ":" } }
    }

    // MARK: - HTML

    private static func withoutComments(_ line: String, inComment: inout Bool) -> String {
        var rest = Substring(line)
        var kept = ""
        while !rest.isEmpty {
            if inComment {
                guard let end = rest.range(of: "-->") else { return kept }
                inComment = false
                rest = rest[end.upperBound...]
            } else if let start = rest.range(of: "<!--") {
                kept += rest[..<start.lowerBound]
                inComment = true
                rest = rest[start.upperBound...]
            } else {
                kept += rest
                break
            }
        }
        return kept
    }

    private static let tags =
        "a|b|br|center|code|details|div|em|h[1-6]|hr|i|img|kbd|li|ol|p|picture|source|span|strong|sub|summary|sup|table|tbody|td|th|thead|tr|ul|video"

    /// Turn images into links, make bare URLs clickable and drop the usual
    /// tags, leaving what is inside backquotes alone.
    private static func withoutHTML(_ line: String) -> String {
        let parts = line.components(separatedBy: "`")
        // An odd number of backquotes: the last one opens nothing.
        return parts.enumerated().map { i, part in
            let isCode = i % 2 == 1 && i < parts.count - 1
            guard !isCode else { return part }
            return part
                .replacing(#"<img\b[^>]*\bsrc="([^"]+)"[^>]*>"#, "[画像]($1)")
                .replacing(#"!\[\]\(([^)\s]+)[^)]*\)"#, "[画像]($1)")
                .replacing(#"!\[([^\]]+)\]\(([^)\s]+)[^)]*\)"#, "[画像: $1]($2)")
                .replacing("</?(?:\(tags))\\b[^>]*>", "")
                .replacing(#"(?<![\(\[<"'=\w/])(https?://[^\s<>()\[\]、。，．）」]+)"#, "<$1>")
        }.joined(separator: "`")
    }
}

private extension String {
    func replacing(_ pattern: String, _ template: String) -> String {
        replacingOccurrences(of: pattern, with: template, options: [.regularExpression, .caseInsensitive])
    }
}
