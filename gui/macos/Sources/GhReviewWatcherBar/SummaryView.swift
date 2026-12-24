import GhrwKit
import SwiftUI

/// One PR's review summary (Claude's verdict file) with the buttons the
/// daemon says fit it. Opened with Space, the まとめ chip or the menu.
struct SummaryView: View {
    let pr: Pr
    @ObservedObject var model: BoardModel

    var body: some View {
        if model.inlineMode, let v = pr.verdict, !v.findings.isEmpty {
            InlineView(pr: pr, verdict: v, model: model)
        } else {
            summary
        }
    }

    /// Findings can go out as inline comments from here.
    private var canInline: Bool {
        guard model.snapshot.hasSubmitReview, pr.kind == "review", let v = pr.verdict else { return false }
        return v.state == "done" && !v.findings.isEmpty && !pr.summaryIsStale
    }

    private var summary: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Button { model.closeSummary() } label: { Text("‹ 一覧に戻る") }
                    .buttonStyle(.borderless)
                    .help("Esc / Space")
                Spacer()
                if model.refreshing {
                    ProgressView().controlSize(.small)
                }
                Button("ブラウザで開く") { model.open(pr.url) }
                    .buttonStyle(.borderless)
            }

            HStack(alignment: .top, spacing: 8) {
                StatusBadge(pr: pr)
                VStack(alignment: .leading, spacing: 2) {
                    Text(pr.title).font(.headline).lineLimit(3).textSelection(.enabled)
                    Text(meta).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                }
            }

            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    review
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if pr.summaryIsStale {
                Label("まとめの後に push されました。まとめを作り直してください。", systemImage: "exclamationmark.triangle")
                    .font(.caption)
                    .foregroundStyle(.orange)
            }
            CommandButton(pr: pr, canInline: canInline, model: model)
        }
    }

    private var meta: String {
        var parts = ["#\(pr.number)", pr.author, pr.repo]
        if let v = pr.verdict, !v.reviewedSha.isEmpty {
            parts.append("レビュー対象 \(short(v.reviewedSha))")
            if pr.summaryIsStale { parts.append("head \(short(pr.headSha))") }
        }
        return parts.joined(separator: " · ")
    }

    @ViewBuilder private var review: some View {
        if let v = pr.verdict {
            switch v.state {
            case "reviewing":
                noSummary("Claude がまとめを作っています…", "終わると自動で表示されます。")
            case "skipped":
                Note(text: "このコミットは見送りにしました。次に push されると、また一覧に出ます。")
                Findings(pr: pr, verdict: v)
            default:
                SummaryAlert(verdict: v)
                Findings(pr: pr, verdict: v)
            }
        } else {
            noSummary("まとめはまだありません", howToGetOne)
        }
    }

    /// Without a summary, show the PR's own description.
    @ViewBuilder private func noSummary(_ text: String, _ detail: String) -> some View {
        if let about = pr.about {
            VStack(alignment: .leading, spacing: 2) {
                Text(text).font(.callout.weight(.semibold))
                Text(.init(detail)).font(.caption).foregroundStyle(.secondary)
            }
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.secondary.opacity(0.12), in: RoundedRectangle(cornerRadius: 6))
            AboutView(pr: pr, about: about)
        } else {
            Placeholder(text: text, detail: detail)
        }
    }

    private var howToGetOne: String {
        if let name = pr.summaryAction { return "下の「\(name)」で作れます。" }
        return pr.kind == "review"
            ? "`config.toml` の `[[actions]]` に「まとめを作る」を足すと、ここから作れます。"
            : "まとめは、レビューを頼まれた PR で作れます。"
    }
}

private func short(_ sha: String) -> String { String(sha.prefix(7)) }

private struct Note: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.callout)
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.secondary.opacity(0.12), in: RoundedRectangle(cornerRadius: 6))
    }
}

/// The summary, coloured like the comment it would post.
private struct SummaryAlert: View {
    let verdict: Verdict

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Image(systemName: icon)
                Text("must \(verdict.must) / want \(verdict.want) / nit \(verdict.nit)")
                    .font(.caption.weight(.semibold))
            }
            .foregroundStyle(color)
            if let summary = verdict.summary, !summary.isEmpty {
                Text(summary).font(.callout).textSelection(.enabled)
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(color.opacity(0.1), in: RoundedRectangle(cornerRadius: 6))
        .overlay(alignment: .leading) {
            Rectangle().fill(color).frame(width: 3)
        }
    }

    private var color: Color {
        switch verdict.tone {
        case .caution: return .red
        case .warning: return .orange
        case .note: return .blue
        }
    }

    private var icon: String {
        switch verdict.tone {
        case .caution: return "exclamationmark.octagon"
        case .warning: return "exclamationmark.triangle"
        case .note: return "info.circle"
        }
    }
}

private struct Findings: View {
    let pr: Pr
    let verdict: Verdict

    var body: some View {
        if verdict.findings.isEmpty {
            if verdict.must + verdict.want + verdict.nit > 0 {
                Text("指摘の中身は判定ファイルにありません（古い形式です）。まとめを作り直すと表示されます。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        } else {
            ForEach(Array(verdict.findings.enumerated()), id: \.offset) { i, f in
                FindingCard(index: i + 1, finding: f,
                            link: f.permalink(repo: pr.repo, sha: verdict.reviewedSha))
            }
        }
    }
}

private struct FindingCard: View {
    let index: Int
    let finding: Finding
    let link: URL?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text("\(index).").foregroundStyle(.secondary)
                SeverityBadge(severity: finding.severity)
                Text(finding.title).font(.callout.weight(.semibold))
            }
            if !finding.path.isEmpty {
                if let link {
                    Link(finding.location, destination: link).font(.caption.monospaced())
                } else {
                    Text(finding.location).font(.caption.monospaced()).foregroundStyle(.secondary)
                }
            }
            part("問題", finding.problem)
            part("影響", finding.impact)
            part("提案", finding.suggestion)
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
    }

    @ViewBuilder private func part(_ label: String, _ text: String) -> some View {
        if !text.isEmpty {
            (Text("\(label): ").bold() + Text(text))
                .font(.caption)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct SeverityBadge: View {
    let severity: String

    var body: some View {
        Text(severity)
            .font(.caption2.weight(.bold))
            .padding(.horizontal, 5)
            .padding(.vertical, 1)
            .background(color.opacity(0.18), in: Capsule())
            .foregroundStyle(color)
    }

    private var color: Color {
        switch severity {
        case "must": return .red
        case "want": return .orange
        default: return .secondary
        }
    }
}

/// Everything that can be done with the PR in one control: pressing it does
/// the likely thing (what the verdict recommends), the arrow has the rest.
private struct CommandButton: View {
    let pr: Pr
    let canInline: Bool
    @ObservedObject var model: BoardModel

    var body: some View {
        if pr.isRunning {
            HStack(spacing: 6) {
                ProgressView().controlSize(.small)
                Text(runningText).lineLimit(1)
            }
            .padding(.vertical, 6)
            .frame(maxWidth: .infinity)
            .background(Color.primary.opacity(0.07), in: RoundedRectangle(cornerRadius: 6))
            .help("終わると自動で更新されます")
        } else if let commands = PrCommands(pr, canInline: canInline) {
            if let primary = commands.primary {
                split(primary, commands)
            } else {
                menuOnly(commands)
            }
        } else {
            Text("この PR に出せる操作はありません（`[[actions]]` の `when` を確認してください）。")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private func split(_ primary: PrCommand, _ commands: PrCommands) -> some View {
        HStack(spacing: 0) {
            Button { run(primary) } label: {
                Text(primary.title)
                    .lineLimit(1)
                    .padding(.vertical, 6)
                    .frame(maxWidth: .infinity)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(commands.isRecommended ? "Claude のおすすめ" : "")
            if !commands.others.isEmpty {
                Rectangle().fill(Color.white.opacity(0.3)).frame(width: 1, height: 16)
                Menu { items(commands) } label: {
                    Image(systemName: "chevron.down")
                        .imageScale(.small)
                        .frame(width: 32, height: 26)
                        .contentShape(Rectangle())
                }
                .menuStyle(.button)
                .buttonStyle(.plain)
                .menuIndicator(.hidden)
                .fixedSize()
                .help("ほかの操作")
                .accessibilityLabel("ほかの操作")
            }
        }
        .foregroundStyle(Color.white)
        .background(Color.accentColor, in: RoundedRectangle(cornerRadius: 6))
    }

    private func menuOnly(_ commands: PrCommands) -> some View {
        Menu { items(commands) } label: {
            HStack(spacing: 6) {
                Text("操作を選ぶ")
                Image(systemName: "chevron.down").imageScale(.small)
            }
            .padding(.vertical, 6)
            .frame(maxWidth: .infinity)
            .contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .background(Color.primary.opacity(0.1), in: RoundedRectangle(cornerRadius: 6))
    }

    @ViewBuilder private func items(_ commands: PrCommands) -> some View {
        ForEach(commands.others, id: \.self) { c in
            if c == .inline { Divider() }
            Button(c.title) { run(c) }
        }
    }

    private func run(_ command: PrCommand) {
        switch command {
        case .action(let name): model.run(action: name, on: pr)
        case .inline: model.inlineMode = true
        }
    }

    private var runningText: String {
        let names = pr.running.map { $0 == Pr.submitReview ? "レビューの送信" : "「\($0)」" }
        return "\(names.joined(separator: "、"))を実行中…"
    }
}

/// Pick findings, edit their text and send them as one review with inline
/// comments. Lines outside the diff go into the body (`submit-review inline`).
private struct InlineView: View {
    let pr: Pr
    let verdict: Verdict
    @ObservedObject var model: BoardModel

    private var draft: InlineDraft { model.draft(for: pr, verdict) }

    private func update(_ change: (inout InlineDraft) -> Void) {
        var d = draft
        change(&d)
        model.setDraft(d, for: pr, verdict)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Button { model.inlineMode = false } label: { Text("‹ まとめに戻る") }
                    .buttonStyle(.borderless)
                    .help("Esc。書きかけはアプリを閉じるまで残ります")
                Spacer()
                Text("\(pr.repo)#\(pr.number) · \(draft.pickedCount)/\(verdict.findings.count) 件を選択")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(verdict.findings.enumerated()), id: \.offset) { i, f in
                        row(i, f)
                    }
                    Text("レビューの本文").font(.caption.weight(.semibold))
                    editor(Binding(get: { draft.body }, set: { v in update { $0.body = v } }), height: 54)
                    Text("差分に出ていない行の指摘は、インラインにできないので本文の「差分外の指摘」に入ります。")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if pr.summaryIsStale {
                Label("まとめの後に push されました。まとめを作り直してください。", systemImage: "exclamationmark.triangle")
                    .font(.caption)
                    .foregroundStyle(.orange)
            }
            HStack {
                Picker("", selection: Binding(get: { draft.event }, set: { v in update { $0.event = v } })) {
                    ForEach(InlineDraft.events) { e in Text(e.label).tag(e.id) }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 240)
                Spacer()
                Button {
                    model.sendInline(pr, verdict)
                } label: {
                    HStack(spacing: 4) {
                        if pr.running.contains(Pr.submitReview) {
                            ProgressView().controlSize(.small)
                        }
                        Text("送る（\(draft.review(findings: verdict.findings).comments.count) 件）")
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(pr.isRunning || pr.summaryIsStale || !draft.canSend(findings: verdict.findings))
            }
        }
    }

    @ViewBuilder private func row(_ i: Int, _ f: Finding) -> some View {
        let picked = draft.picked.indices.contains(i) && draft.picked[i]
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Toggle("", isOn: Binding(get: { picked }, set: { v in update { $0.picked[i] = v } }))
                    .toggleStyle(.checkbox)
                    .labelsHidden()
                    .disabled(f.path.isEmpty || f.lineStart == 0)
                SeverityBadge(severity: f.severity)
                Text(f.title).font(.callout.weight(.semibold)).lineLimit(2)
                Spacer(minLength: 0)
                if let link = f.permalink(repo: pr.repo, sha: verdict.reviewedSha) {
                    Link(f.location, destination: link).font(.caption.monospaced()).lineLimit(1)
                }
            }
            if picked {
                editor(Binding(get: { draft.bodies.indices.contains(i) ? draft.bodies[i] : "" },
                               set: { v in update { $0.bodies[i] = v } }),
                       height: 84)
            }
        }
        .padding(6)
        .background(Color.primary.opacity(picked ? 0.06 : 0.02), in: RoundedRectangle(cornerRadius: 6))
    }

    private func editor(_ text: Binding<String>, height: CGFloat) -> some View {
        TextEditor(text: text)
            .font(.caption)
            .frame(height: height)
            .overlay(RoundedRectangle(cornerRadius: 4).stroke(Color.secondary.opacity(0.3)))
    }
}
