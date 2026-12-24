import GhrwKit
import SwiftUI

struct BoardView: View {
    @ObservedObject var model: BoardModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let pr = model.summaryPr {
                SummaryView(pr: pr, model: model)
                    .frame(minHeight: 200, idealHeight: 500, maxHeight: 520)
            } else {
                list
            }
            Divider()
            Footer(model: model)
        }
        .padding(10)
        .frame(width: 520)
        .background(KeyCommands(model: model))
    }

    @ViewBuilder private var list: some View {
        Picker("", selection: $model.tab) {
            ForEach(Tab.allCases) { tab in
                Text("\(tab.label) \(model.count(in: tab))").tag(tab)
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()

        HStack {
            Picker("", selection: $model.filter) {
                ForEach(TimeFilter.allCases) { f in Text(f.label).tag(f) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .frame(width: 160)
            .help("更新された時間で絞る（Tab で切り替え）")
            Toggle("まとめあり", isOn: $model.summaryOnly)
                .toggleStyle(.button)
                .controlSize(.small)
                .help("Claude のまとめがある PR だけにする（s）")
            Spacer()
            if model.refreshing {
                ProgressView().controlSize(.small)
                Text("取得中…").font(.caption).foregroundStyle(.secondary)
            }
        }

        NarrowBar(model: model)

        content
            .frame(minHeight: 120, idealHeight: 420, maxHeight: 440)
    }

    @ViewBuilder private var content: some View {
        switch model.link {
        case .down(let why):
            DaemonDown(why: why, model: model)
        case .incompatible(let v):
            Placeholder(text: "daemon のプロトコル版が違います（daemon: \(v)、アプリ: \(protocolVersion)）",
                        detail: model.daemonFacts.canRestart
                            ? "前の版の daemon が残っています。左下の状態から「再起動」してください。"
                            : "daemon とアプリを同じ版にそろえてください。")
        case .connecting:
            Placeholder(text: "接続中…", detail: nil)
        case .connected:
            if model.tab == .auto {
                AutoList(actions: model.autoRows, narrowed: !model.narrow.isEmpty, selected: model.selected, open: model.open)
            } else {
                let rows = model.rows
                if rows.isEmpty && !model.narrow.isEmpty {
                    Placeholder(text: "絞り込みに合う PR はありません", detail: "「解除」で全部出ます。")
                } else if rows.isEmpty {
                    Placeholder(text: model.summaryOnly ? "まとめのある PR はありません"
                                    : model.tab == .today ? "今やることはありません" : "PR はありません",
                                detail: model.summaryOnly ? "「まとめあり」を外すと全部出ます（s）。" : nil)
                } else {
                    ScrollViewReader { proxy in
                        ScrollView {
                            LazyVStack(alignment: .leading, spacing: 2) {
                                ForEach(Array(rows.enumerated()), id: \.element.id) { i, pr in
                                    PrRow(pr: pr, isSelected: i == model.selected, model: model) {
                                        model.selected = i
                                    }
                                    .id(pr.id)
                                }
                            }
                        }
                        .onChange(of: model.selected) { i in
                            if rows.indices.contains(i) { proxy.scrollTo(rows[i].id) }
                        }
                    }
                }
            }
        }
    }
}

struct Placeholder: View {
    let text: String
    let detail: String?

    var body: some View {
        VStack(spacing: 6) {
            Text(text).font(.headline)
            if let detail { Text(.init(detail)).font(.caption).foregroundStyle(.secondary) }
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding()
    }
}

struct PrRow: View {
    let pr: Pr
    let isSelected: Bool
    @ObservedObject var model: BoardModel
    /// Called before the click runs, to move the keyboard selection here.
    let onClick: () -> Void
    @State private var hover = false

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            StatusBadge(pr: pr)
            VStack(alignment: .leading, spacing: 2) {
                Text(pr.title).lineLimit(2)
                HStack(spacing: 6) {
                    // Number and author are always whole; the rest gives way.
                    Text(verbatim: "#\(pr.number)").fontWeight(.semibold).fixedSize()
                    Text(pr.author).foregroundStyle(.primary).fixedSize()
                    Text(pr.repoName).truncationMode(.middle).layoutPriority(1).help(pr.repo)
                    if let v = pr.verdict { Text(verdictText(v)) }
                    if let t = parseTime(pr.updatedAt) {
                        Text(t, style: .relative)
                    }
                    if let rule = pr.rule {
                        Text(ruleText(rule)).foregroundStyle(rule.expired ? Color.orange : Color.secondary)
                    }
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
            }
            Spacer(minLength: 0)
            if pr.isRunning {
                ProgressView()
                    .controlSize(.small)
                    .help("実行中: \(pr.running.map { $0 == Pr.submitReview ? "レビューの送信" : $0 }.joined(separator: "、"))")
            }
            if pr.autoMerge != nil {
                Text("自動マージ")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.green)
                    .padding(.horizontal, 5)
                    .padding(.vertical, 2)
                    .overlay(RoundedRectangle(cornerRadius: 4).stroke(Color.green.opacity(0.6)))
                    .help("GitHub のオートマージが ON（\(pr.autoMerge ?? "")）")
            }
            if pr.verdict?.hasSummary == true {
                Button {
                    onClick()
                    model.openSummary(pr)
                } label: {
                    Text("まとめ").font(.caption.weight(.semibold))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .tint(pr.recommendedAction != nil ? .orange : nil)
                .help("まとめを開く（Space）")
            }
        }
        .padding(.vertical, 4)
        .padding(.horizontal, 6)
        .background(background, in: RoundedRectangle(cornerRadius: 5))
        .contentShape(Rectangle())
        .onHover { hover = $0 }
        .onTapGesture {
            onClick()
            model.activate(pr)
        }
        .help(rowHelp)
        .contextMenu { menu }
    }

    private var rowHelp: String {
        let other = model.snapshot.hasOnSelect ? "o で on_select を実行" : "o でブラウザで開く"
        if pr.kind == "assigned" {
            return model.snapshot.hasOnSelect ? "クリック / Enter で on_select を実行" : "クリック / Enter でブラウザで開く"
        }
        return "クリック / Enter でまとめを開く（\(other)）"
    }

    private var background: Color {
        if isSelected { return Color.accentColor.opacity(0.22) }
        return hover ? Color.primary.opacity(0.08) : .clear
    }

    @ViewBuilder private var menu: some View {
        if model.snapshot.hasOnSelect {
            Button("on_select を実行（o）") { model.runOnSelect(pr) }
        }
        Button("ブラウザで開く") { model.open(pr.url) }
        if pr.kind != "assigned" {
            Button("まとめを見る（Enter）") { model.openSummary(pr) }
        }
        Divider()
        Button("この作者で絞る（\(pr.author)）") { model.narrow.author = pr.author }
        Button("このリポジトリで絞る（\(pr.repoName)）") { model.narrow.repo = pr.repo }
        if !pr.actions.isEmpty {
            Divider()
            ForEach(pr.actions, id: \.self) { name in
                Button(name == pr.recommendedAction ? "\(name)（おすすめ）" : name) {
                    model.run(action: name, on: pr)
                }
                .disabled(pr.isRunning)
            }
        }
        if pr.kind != "mine" {
            Divider()
            Menu("ルールを追加（見直しは \(ruleReviewDays) 日後）") {
                ruleMenu("この作者（\(pr.author)）", .author(pr.author))
                ruleMenu("このリポジトリ（\(pr.repo)）", .repo(pr.repo))
                ForEach(pr.labels, id: \.self) { label in
                    ruleMenu("このラベル（\(label)）", .label(label))
                }
            }
        }
    }

    private func ruleMenu(_ title: String, _ target: RuleTarget) -> some View {
        Menu(title) {
            ForEach(rulePolicies) { p in
                Button(p.label) { model.addRule(target, policy: p.id) }
            }
        }
    }

    private func ruleText(_ r: RuleRef) -> String {
        let policy = pr.policyLabel ?? pr.policy ?? ""
        return "\(r.guard_ ? "ガード" : "ルール") \(r.id) → \(policy)\(r.expired ? "（見直し日を過ぎています）" : "")"
    }

    private func verdictText(_ v: Verdict) -> String {
        if v.state == "reviewing" { return "Claude レビュー中" }
        if v.state == "skipped" { return "見送り" }
        return "must \(v.must) / want \(v.want) / nit \(v.nit)"
    }
}

struct StatusBadge: View {
    let pr: Pr

    var body: some View {
        Text(pr.statusLabel ?? (pr.kind == "assigned" ? "アサイン" : "—"))
            .font(.caption.weight(.semibold))
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .frame(minWidth: 72)
            .background(color.opacity(0.18), in: Capsule())
            .foregroundStyle(color)
    }

    private var color: Color {
        switch pr.status {
        case "ci_failed", "conflict": return .red
        case "new", "rereview", "decide", "action": return .orange
        case "reviewing", "auto": return .purple
        case "approved", "ready": return .green
        default: return .secondary
        }
    }
}

struct AutoList: View {
    let actions: [AutoAction]
    let narrowed: Bool
    let selected: Int
    let open: (String) -> Void

    var body: some View {
        if actions.isEmpty {
            Placeholder(text: narrowed ? "絞り込みに合うものはありません" : "自動で進めたものはまだありません", detail: nil)
        } else {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 6) {
                    ForEach(Array(actions.enumerated()), id: \.element.id) { i, a in
                        VStack(alignment: .leading, spacing: 2) {
                            HStack {
                                Text(a.action).font(.caption.weight(.semibold))
                                Text("\(a.repo)#\(a.number)")
                                Spacer()
                                if let t = parseTime(a.at) {
                                    Text(t, style: .relative).foregroundStyle(.secondary)
                                }
                            }
                            Text("方針 \(a.policy)（\(a.rule)）\(a.note.isEmpty ? "" : " · \(a.note)")")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(2)
                        }
                        .padding(4)
                        .background(i == selected ? Color.accentColor.opacity(0.22) : .clear,
                                    in: RoundedRectangle(cornerRadius: 5))
                        .contentShape(Rectangle())
                        .onTapGesture { if let u = a.url { open(u.absoluteString) } }
                    }
                }
            }
        }
    }
}

struct Footer: View {
    @ObservedObject var model: BoardModel

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let e = model.pollError {
                Text("取得に失敗: \(e)").foregroundStyle(.red)
            }
            ForEach(model.snapshot.warnings, id: \.self) { w in
                Text(w).foregroundStyle(.orange)
            }
            if let n = model.notice {
                Text(n).foregroundStyle(.secondary)
            }
            if let command = model.daemonConfirm {
                DaemonConfirm(command: command, model: model)
            }
            HStack {
                DaemonMenu(model: model)
                if case .connected = model.link, let t = parseTime(model.snapshot.polledAt) {
                    Text("更新 \(t, style: .relative) 前")
                }
                Spacer()
                if let hint = model.hotkeyHint {
                    Text(hint).foregroundStyle(.secondary)
                }
                LoginItemToggle()
                Button("取り直す") { model.refresh() }
                    .disabled(model.link == .connecting)
                Button("終了") { NSApplication.shared.terminate(nil) }
            }
        }
        .font(.caption)
        .lineLimit(2)
    }
}

/// The TUI's keys, as invisible buttons with keyboard shortcuts: j/k and
/// arrows move, Enter / Space open the summary, o runs on_select (or opens),
/// 1-4 switch tabs, Tab cycles the time filter, / searches, Esc drops the
/// search and the author / repository filters, r refreshes. Right-click
/// covers the TUI's `a` and `R`. In the summary, Esc / Delete / Space go back;
/// on the inline screen only Esc does, so typing is left alone.
struct KeyCommands: View {
    @ObservedObject var model: BoardModel

    var body: some View {
        ZStack {
            if model.summaryPr != nil && model.inlineMode {
                // Text is being edited here: only Esc, no plain-letter keys.
                key(.escape) { model.back() }
            } else if model.summaryPr != nil {
                key(.escape) { model.back() }
                key(.delete) { model.back() }
                key(.space) { model.back() }
                key("r") { model.refresh() }
            } else if model.searching {
                // Typing: Enter and Esc are the field's own.
                EmptyView()
            } else {
                key("/") { model.searching = true }
                if !model.narrow.isEmpty {
                    key(.escape) { model.narrow = Narrow() }
                }
                key("j") { model.moveSelection(1) }
                key(.downArrow) { model.moveSelection(1) }
                key("k") { model.moveSelection(-1) }
                key(.upArrow) { model.moveSelection(-1) }
                key(.return) { model.activateSelected() }
                key(.space) { model.openSummaryForSelected() }
                key("o") { model.runOnSelectForSelected() }
                key("1") { model.tab = .today }
                key("2") { model.tab = .review }
                key("3") { model.tab = .mine }
                key("4") { model.tab = .auto }
                key(.tab) { model.filter = model.filter.next }
                key("s") { model.summaryOnly.toggle() }
                key("r") { model.refresh() }
            }
        }
        .frame(width: 0, height: 0)
        .opacity(0)
        .accessibilityHidden(true)
    }

    private func key(_ k: KeyEquivalent, _ action: @escaping () -> Void) -> some View {
        Button("", action: action).keyboardShortcut(k, modifiers: [])
    }
}
