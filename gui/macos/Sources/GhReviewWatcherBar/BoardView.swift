import GhrwKit
import SwiftUI

struct BoardView: View {
    @ObservedObject var model: BoardModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Picker("", selection: $model.tab) {
                ForEach(Tab.allCases) { tab in
                    Text("\(tab.label) \(model.snapshot.count(in: tab))").tag(tab)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()

            content
                .frame(minHeight: 120, maxHeight: 440)

            Divider()
            Footer(model: model)
        }
        .padding(10)
        .frame(width: 520)
    }

    @ViewBuilder private var content: some View {
        switch model.link {
        case .down(let why):
            Placeholder(text: why, detail: "`gh-review-watcher daemon` を起動してください。3 秒ごとにつなぎ直します。")
        case .incompatible(let v):
            Placeholder(text: "daemon のプロトコル版が違います（daemon: \(v)、アプリ: \(protocolVersion)）",
                        detail: "daemon とアプリを同じ版にそろえてください。")
        case .connecting:
            Placeholder(text: "接続中…", detail: nil)
        case .connected:
            if model.tab == .auto {
                AutoList(actions: model.snapshot.autoActions, open: model.open)
            } else {
                let rows = model.snapshot.rows(in: model.tab)
                if rows.isEmpty {
                    Placeholder(text: model.tab == .today ? "今やることはありません" : "PR はありません", detail: nil)
                } else {
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 2) {
                            ForEach(rows) { pr in
                                PrRow(pr: pr, model: model)
                            }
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
    @ObservedObject var model: BoardModel
    @State private var hover = false

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            StatusBadge(pr: pr)
            VStack(alignment: .leading, spacing: 2) {
                Text(pr.title).lineLimit(2)
                HStack(spacing: 6) {
                    Text("\(pr.repo)#\(pr.number)")
                    Text(pr.author)
                    if let rule = pr.rule {
                        Text(ruleText(rule)).foregroundStyle(rule.expired ? Color.orange : Color.secondary)
                    }
                    if let v = pr.verdict { Text(verdictText(v)) }
                    if let t = parseTime(pr.updatedAt) {
                        Text(t, style: .relative)
                    }
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 4)
        .padding(.horizontal, 6)
        .background(hover ? Color.primary.opacity(0.08) : .clear, in: RoundedRectangle(cornerRadius: 5))
        .contentShape(Rectangle())
        .onHover { hover = $0 }
        .onTapGesture { model.open(pr.url) }
        .contextMenu { menu }
    }

    @ViewBuilder private var menu: some View {
        Button("ブラウザで開く") { model.open(pr.url) }
        if !model.snapshot.actions.isEmpty {
            Divider()
            ForEach(model.snapshot.actions, id: \.self) { name in
                Button(name) { model.run(action: name, on: pr) }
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
    let open: (String) -> Void

    var body: some View {
        if actions.isEmpty {
            Placeholder(text: "自動で進めたものはまだありません", detail: nil)
        } else {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 6) {
                    ForEach(actions) { a in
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
            HStack {
                if case .connected = model.link, let t = parseTime(model.snapshot.polledAt) {
                    Text("更新 \(t, style: .relative) 前")
                }
                Spacer()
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
