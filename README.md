# gh-review-watcher

GitHub上の自分に関係するPR（レビュー依頼・レビュー済み・自分のPR・アサイン）をポーリングで監視し、状態ごとに見せるTUIアプリ。

## 機能

- 1 回の GraphQL 問い合わせ（`gh api graphql`）で 4 種類の PR を取得
  - レビュー依頼（`review-requested:<自分>`）
  - レビュー済みで、まだ開いている他人の PR（`reviewed-by:<自分>`）
  - 自分の PR（`author:<自分>`）
  - アサイン（`assignee:<自分>`）
- PR ごとに状態（新着・再レビュー・作者待ち・CI 失敗・マージ待ちなど）を判定して表示
- 「今やること」「レビュー依頼」「自分の PR」の 3 タブ。各タブは自分の番の PR が上に来る
- 新規PR検出時に任意のコマンドを実行（macOS通知、zellijペイン起動など）
- Enter押下で選択PRに対するアクション実行
- 時間ベースのフィルタ（All / 24h / 7d）でアクティブなPRに絞り込み
- リフレッシュ中のインジケーター表示

## キーバインド

| キー | アクション |
|------|-----------|
| `q` | 終了 |
| `j` / `k` | 上下移動 |
| `Enter` | 選択PRのアクション実行 (`[on_select]`) |
| `a` | 手動アクションメニューを開く (`[[actions]]`) |
| `r` | 手動リフレッシュ |
| `1` / `2` / `3` | タブ切り替え（今やること / レビュー依頼 / 自分の PR） |
| `Tab` | フィルタ切り替え (All → 24h → 7d) |

メニュー表示中: `j`/`k` で移動、`Enter` で実行、`Esc`/`a`/`q` で閉じる。

## 設定

`~/.config/gh-review-watcher/config.toml`:

```toml
# ポーリング間隔（秒）
interval = 120

# 新規PR検出時: macOS通知
[[on_new_pr]]
name = "notify"
command = """/Applications/Utilities/Notifier.app/Contents/MacOS/Notifier \
  --type banner --title "PR Review Request" \
  --subtitle "{repo} #{number}" \
  --message "{title} by @{author}" \
  --sound default"""

# 新規PR検出時: zellijでfloatingペインを開いてレビュー開始
[[on_new_pr]]
name = "review-pane"
command = """zellij action new-pane --floating --name "Review: {repo}#{number}" -- \
  claude --dangerously-skip-permissions -p \
  "PR #{number} in {repo} をレビューしてください。URL: {url}"""

# Enter押下時: ブラウザでPRを開く
[on_select]
command = "open {url}"

# 手動アクション: `a` でメニューを開き、選択中PRに対して実行
[[actions]]
name = "Rebase"
command = "gh pr update-branch {number} -R {repo} --rebase"

[[actions]]
name = "Approve"
command = "gh pr review {number} -R {repo} --approve"

[[actions]]
name = "Copy URL"
command = "printf %s {url} | pbcopy"
```

### 状態

| 種別 | id | 表示 | 決め方 |
|------|----|------|--------|
| レビュー | `new` | 新着 | 依頼中で、自分のレビューがまだ無い |
| レビュー | `rereview` | 再レビュー | 自分のレビューの後に再依頼が来たか、push があった |
| レビュー | `waiting_author` | 作者待ち | 自分の最新レビューがコメント・変更依頼で、その後 push が無い |
| レビュー | `approved` | Approve 済み | 自分の最新レビューが Approve で、その後 push が無い |
| 自分 | `draft` | 下書き | draft |
| 自分 | `action` | 要対応 | 今の head への変更依頼があるか、未解決スレッドの最後が他人 |
| 自分 | `ci_failed` | CI 失敗 | 最新 commit のチェックが FAILURE / ERROR |
| 自分 | `conflict` | コンフリクト | base とコンフリクト |
| 自分 | `ready` | マージ待ち | Approve 済みでチェックも通っている（チェックが無い場合も含む） |
| 自分 | `waiting_review` | レビュー待ち | 上のどれでもない |

アサインだけの PR には状態がありません。上から順に判定し、最初に当たったものになります。

### フックの種類

`on_new_pr`・`on_poll`・`on_remove` の対象は、これまでどおり**レビュー依頼とアサインの PR だけ**です。自分の PR やレビュー済みの PR が一覧に増えても、これらが走るタイミングは変わりません。`on_status_change` だけは全種別の PR が対象です。

| フック | タイミング | 対象 |
|--------|-----------|------|
| `[[on_new_pr]]` | 新しいレビュー依頼を検出した時 | 検出されたPR |
| `[[on_poll]]` | 毎ポーリング（PRごとに1回） | 依頼中の全PR |
| `[[on_remove]]` | レビュー依頼・アサインから外れた時（マージ・クローズ・レビュー提出・依頼解除等） | 外れたPR |
| `[[on_status_change]]` | 前回のポーリングから状態が変わった時 | 状態が変わったPR（自分の PR も含む） |
| `[on_select]` | Enter押下時（既定の1アクション） | 選択中のPR |
| `[[actions]]` | `a` で開くメニューから選択実行（複数可） | 選択中のPR |

### `when` で絞る

`[[on_new_pr]]` `[[on_poll]]` `[[on_remove]]` `[[on_status_change]]` には `when` を付けられます。指定したリストに PR の値が含まれるときだけ走ります（書いていない項目は何でも通る）。

```toml
# 自分の PR が CI 失敗・コンフリクトになったら通知
[[on_status_change]]
name = "notify-mine"
command = "osascript -e 'display notification \"{status}: {title}\" with title \"{repo}#{number}\"'"
when = { kind = ["mine"], status = ["ci_failed", "conflict", "action"] }

# 作者が直して再レビューになったら通知
[[on_status_change]]
name = "notify-rereview"
command = "osascript -e 'display notification \"{title}\" with title \"再レビュー {repo}#{number}\"'"
when = { kind = ["review"], status = ["rereview"] }
```

| キー | 値 |
|------|----|
| `kind` | `review` / `mine` / `assigned` |
| `status` | 状態の id（上の表） |
| `prev_status` | 変化する前の状態の id（`on_status_change` 向け） |

知らない値を書くと起動時に警告します（そのままでは一度も当たらないため）。

### 状態の保存

既知の PR、状態、`on_poll` を実行済みの PR、状態変化の履歴を SQLite に保存します。場所は `$XDG_STATE_HOME/gh-review-watcher/state.db`（未設定なら `~/.local/state/gh-review-watcher/state.db`）です。

- 止めている間に来たレビュー依頼も、次に起動したときに `on_new_pr` が走ります。
- 再起動しても、同じ PR に `on_poll` がもう一度走ることはありません。
- 初めて起動したとき（DB が空のとき）は、今開いている PR を既知として記録するだけで、フックは走りません。
- 保存をやり直したいときは `state.db` を消してください。

### テンプレート変数

| 変数 | 内容 |
|------|------|
| `{repo}` | リポジトリ名 (owner/repo) |
| `{number}` | PR番号 |
| `{title}` | PRタイトル |
| `{author}` | PR作成者 |
| `{url}` | PRのURL |
| `{labels}` | PRのラベル（カンマ区切り） |
| `{kind}` | 種別（`review` / `mine` / `assigned`） |
| `{status}` | 状態の id（上の表。アサインだけの PR は空） |
| `{head_sha}` | head の commit SHA |
| `{prev_status}` | 変化する前の状態の id（`on_status_change` のみ。ほかは空） |

### 設定例

[examples/config.toml](examples/config.toml) に、macOS + Zellij + Claude Code を使ったPRレビュー自動化の設定例があります。

## インストール

### Nix Flake

```nix
# flake.nix の inputs に追加
gh-review-watcher = {
  url = "github:EdV4H/gh-review-watcher";
  inputs.nixpkgs.follows = "nixpkgs";
};
```

### Cargo

```bash
cargo install --path crates/ghrw-tui
```

## ビルド

```bash
nix build
# or
cargo build --release
```

## 構成

Cargo workspace です。UI に依存しない処理は `ghrw-core` に置き、各 UI はそれを使います。

| crate | 役割 |
|-------|------|
| `crates/ghrw-core` | PR の取得（`github`、`gh api graphql`）、状態の判定（`status`）、設定の読み込み、テンプレート展開とフック実行、ポーリングごとの差分判定（`poll`）、状態の保存（`store`、SQLite）、ポーリングのループ（`watcher`） |
| `crates/ghrw-tui` | TUI（バイナリ名 `gh-review-watcher`） |

```bash
cargo test   # ghrw-core の単体テスト
```

## 前提条件

- [GitHub CLI (`gh`)](https://cli.github.com/) がインストール・認証済みであること
