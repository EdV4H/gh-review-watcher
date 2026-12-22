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
                    Text(meta).font(.caption).foregroundStyle(.secondary).lineLimit(1)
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
            if pr.isRunning {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(runningText).font(.caption).foregroundStyle(.secondary)
                }
            }
            if canInline {
                Button { model.inlineMode = true } label: {
                    Text("指摘を選んでインラインコメントで送る…").frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
                .help("指摘ごとに該当行へコメントします。文面は送る前に直せます")
                .disabled(pr.isRunning)
            }
            Buttons(pr: pr, model: model)
        }
    }

    private var runningText: String {
        let names = pr.running.map { $0 == Pr.submitReview ? "レビューの送信" : "「\($0)」" }
        return "\(names.joined(separator: "、"))を実行中… 終わると自動で更新されます"
    }

    private var meta: String {
        var parts = ["\(pr.repo)#\(pr.number)", pr.author]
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
                Placeholder(text: "Claude がまとめを作っています…", detail: "終わると自動で表示されます。")
            case "skipped":
                Note(text: "このコミットは見送りにしました。次に push されると、また一覧に出ます。")
                Findings(pr: pr, verdict: v)
            default:
                SummaryAlert(verdict: v)
                Findings(pr: pr, verdict: v)
            }
        } else {
            Placeholder(text: "まとめはまだありません",
                        detail: pr.actions.isEmpty ? "`config.toml` の `[[actions]]` に「まとめを作る」を足すと、ここから作れます。" : "下のボタン（例: まとめを作る）で作れます。")
        }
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

/// The PR's `[[actions]]`; the one the verdict recommends is filled in.
private struct Buttons: View {
    let pr: Pr
    @ObservedObject var model: BoardModel

    var body: some View {
        if pr.actions.isEmpty {
            Text("この PR に出せるボタンはありません（`[[actions]]` の `when` を確認してください）。")
                .font(.caption)
                .foregroundStyle(.secondary)
        } else {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 6)], alignment: .leading, spacing: 6) {
                ForEach(pr.actions, id: \.self) { name in
                    if name == pr.recommendedAction {
                        Button { model.run(action: name, on: pr) } label: { label(name) }
                            .buttonStyle(.borderedProminent)
                            .help("判定ファイルのおすすめ")
                    } else {
                        Button { model.run(action: name, on: pr) } label: { label(name) }
                            .buttonStyle(.bordered)
                    }
                }
            }
            // One thing at a time per PR: the rest wait until it ends.
            .disabled(pr.isRunning)
        }
    }

    private func label(_ name: String) -> some View {
        HStack(spacing: 4) {
            if pr.running.contains(name) {
                ProgressView().controlSize(.small)
            }
            Text(name).lineLimit(1)
        }
        .frame(maxWidth: .infinity)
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
