import GhrwKit
import SwiftUI

/// Search and the author / repository menus above the list.
struct NarrowBar: View {
    @ObservedObject var model: BoardModel

    var body: some View {
        HStack(spacing: 6) {
            search
            choice("作者", current: model.narrow.author, choices: model.authorChoices, name: { $0 }) {
                model.narrow.author = $0
            }
            choice("リポジトリ", current: model.narrow.repo, choices: model.repoChoices,
                   name: { $0.split(separator: "/").last.map(String.init) ?? $0 }) {
                model.narrow.repo = $0
            }
            if !model.narrow.isEmpty {
                Button("解除") { model.narrow = Narrow() }
                    .buttonStyle(.borderless)
                    .controlSize(.small)
                    .help("絞り込みを全部外す（Esc）")
            }
        }
    }

    /// The text field is only there while typing: AppKit would otherwise put
    /// the cursor in it on opening, and j/k would type instead of move.
    private var search: some View {
        HStack(spacing: 4) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            if model.searching {
                SearchField(model: model)
            } else {
                Button { model.searching = true } label: {
                    Text(model.narrow.text.isEmpty ? "番号・作者・タイトルで検索（/）" : model.narrow.text)
                        .foregroundStyle(model.narrow.text.isEmpty ? Color.secondary : Color.primary)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            if !model.narrow.text.isEmpty {
                Button { model.narrow.text = "" } label: {
                    Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("検索の文字を消す")
            }
        }
        .font(.callout)
        .padding(.horizontal, 7)
        .padding(.vertical, 4)
        .background(Color.primary.opacity(0.07), in: RoundedRectangle(cornerRadius: 6))
    }

    private func choice(_ title: String, current: String?, choices: [NarrowChoice],
                        name: @escaping (String) -> String, set: @escaping (String?) -> Void) -> some View {
        Menu {
            Button("すべて") { set(nil) }
            Divider()
            ForEach(choices) { c in
                Button { set(c.name) } label: {
                    if c.name == current {
                        Label("\(c.name)（\(c.count)）", systemImage: "checkmark")
                    } else {
                        Text("\(c.name)（\(c.count)）")
                    }
                }
            }
        } label: {
            Text(current.map(name) ?? title).lineLimit(1)
        }
        .controlSize(.small)
        .frame(maxWidth: 130)
        .fixedSize(horizontal: true, vertical: false)
        .tint(current == nil ? nil : .accentColor)
        .help(current ?? "\(title)で絞る")
    }
}

private struct SearchField: View {
    @ObservedObject var model: BoardModel
    @FocusState private var focused: Bool

    var body: some View {
        TextField("番号・作者・タイトルで検索", text: $model.narrow.text)
            .textFieldStyle(.plain)
            .focused($focused)
            // Enter goes back to the list, so j/k work on the result.
            .onSubmit { model.searching = false }
            .onExitCommand {
                model.narrow.text = ""
                model.searching = false
            }
            .onAppear { DispatchQueue.main.async { focused = true } }
            .onChange(of: focused) { now in
                if !now { model.searching = false }
            }
    }
}
