import GhrwKit
import SwiftUI

/// The PR as its author describes it, for when there is no summary to read.
struct AboutView: View {
    let pr: Pr
    let about: About
    @State private var showFiles = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            facts
            if !about.files.isEmpty {
                DisclosureGroup("変更ファイル", isExpanded: $showFiles) {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(about.files, id: \.self) { Text($0) }
                        if Int(about.changedFiles) > about.files.count {
                            Text("ほか \(Int(about.changedFiles) - about.files.count) 件")
                                .foregroundStyle(.secondary)
                        }
                    }
                    .font(.caption.monospaced())
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, 4)
                }
                .font(.caption)
            }
            Divider()
            let blocks = Markdown.blocks(about.body)
            if blocks.isEmpty {
                Text("説明は書かれていません。").font(.callout).foregroundStyle(.secondary)
            } else {
                ForEach(Array(blocks.enumerated()), id: \.offset) { _, b in
                    MarkdownBlockView(block: b)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var facts: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                Text("+\(about.additions)").foregroundStyle(.green)
                Text("−\(about.deletions)").foregroundStyle(.red)
                Text("\(about.changedFiles) ファイル").foregroundStyle(.secondary)
            }
            Text("\(about.head) → \(about.base)")
                .foregroundStyle(.secondary)
                .textSelection(.enabled)
            if !pr.labels.isEmpty {
                Text("ラベル: \(pr.labels.joined(separator: ", "))").foregroundStyle(.secondary)
            }
        }
        .font(.caption)
    }
}

private struct MarkdownBlockView: View {
    let block: MarkdownBlock

    var body: some View {
        switch block {
        case .heading(let level, let text):
            words(text)
                .font(level <= 2 ? .headline : .subheadline.weight(.semibold))
                .padding(.top, 4)
        case .paragraph(let text):
            words(text).font(.callout)
        case .item(let indent, let marker, let text):
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(marker).foregroundStyle(.secondary)
                words(text)
            }
            .font(.callout)
            .padding(.leading, CGFloat(indent) * 14)
        case .quote(let text):
            words(text)
                .font(.callout)
                .foregroundStyle(.secondary)
                .padding(.leading, 10)
                .overlay(alignment: .leading) {
                    Rectangle().fill(Color.secondary.opacity(0.4)).frame(width: 3)
                }
        case .code(let text):
            ScrollView(.horizontal) {
                Text(text)
                    .font(.caption.monospaced())
                    .textSelection(.enabled)
                    .padding(8)
            }
            .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 6))
        case .table(let rows):
            Grid(alignment: .topLeading, horizontalSpacing: 10, verticalSpacing: 4) {
                ForEach(Array(rows.enumerated()), id: \.offset) { i, row in
                    GridRow {
                        ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                            words(cell).font(i == 0 ? .caption.weight(.semibold) : .caption)
                        }
                    }
                    if i == 0 { Divider() }
                }
            }
        case .rule:
            Divider()
        }
    }

    private func words(_ text: String) -> some View {
        Text(Markdown.inline(text))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
    }
}
