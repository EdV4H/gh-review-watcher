# examples/scripts

`examples/config.toml` の hook から呼ばれるヘルパースクリプトの例です。
そのまま使う必要はなく、自分のワークフローに合わせて改変する土台としてどうぞ。

## スクリプト

| スクリプト | 呼ばれる hook | 役割 |
|---|---|---|
| `review-pr.sh` | `on_new_pr` (review-tab) | Zellij タブ内で PR をレビュー。**PR の CI 状態を取得してレポートに表示し、CI が失敗していれば自動で `request-changes` を送る**（二重送信ガード付き）。`claude -p /review` で分析し固定テンプレに整形して表示、`[a]pprove / [c]omment / [d]iscuss / [o]pen / [q]uit` を対話選択 |
| `auto-review.sh` | `on_new_pr` (auto-review) / `on_status_change` (auto-rereview) / `actions` | rules.toml の方針（`{policy}`）に沿って Claude にレビューさせ、まとめコメントか Approve を 1 件だけ送る。Claude には読み取りのツールしか渡さず、GitHub に書くのはスクリプトの `gh api` だけ。Approve はレビューした commit に固定。判定ファイルを書き、操作を `gh-review-watcher record-action` で記録する。レビュー観点は `auto-review-prompt.md`（`AUTO_REVIEW_PROMPT` で差し替え可） |
| `close-merged-review-tab.sh` | `on_remove` | マージ/クローズ等で消えた PR のレビュータブを Zellij から閉じる |

## 設置

`config.toml` は拡張子なしのコマンド名 (`review-pr` / `close-merged-review-tab`) で
参照しているので、PATH 上にその名前で置く（シンボリックリンク推奨）:

```sh
mkdir -p ~/.local/bin
ln -sf "$PWD/review-pr.sh"               ~/.local/bin/review-pr
ln -sf "$PWD/close-merged-review-tab.sh" ~/.local/bin/close-merged-review-tab
ln -sf "$PWD/auto-review.sh"             ~/.local/bin/auto-review   # 同じ場所の auto-review-prompt.md を読む
# ~/.local/bin が PATH に入っていること
```

## 依存

- [Zellij](https://zellij.dev/) — タブ操作 (`zellij action ...`)
- [Claude Code](https://claude.com/claude-code) — `claude` CLI。`review-pr.sh` は
  スラッシュコマンド `/review` を使う。`auto-review.sh` は `--json-schema` で
  構造化した結果を受け取る（Claude Code の新しめのバージョンが必要）
- `gh-review-watcher` — `auto-review.sh` が `record-action` サブコマンドで記録する
- `gh` (GitHub CLI), `jq`

いずれも `{repo}` `{number}` `{url}` などの値は gh-review-watcher が hook 実行時に
展開して引数で渡す。スクリプト自体にトークン等の秘密は含まれていない。
