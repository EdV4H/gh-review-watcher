# Changelog

リリースごとの変更です。書式は [Keep a Changelog](https://keepachangelog.com/ja/1.1.0/)、
版の付け方は [Semantic Versioning](https://semver.org/lang/ja/) に沿います。
`vX.Y.Z` のタグを打つと、その版の節がリリースノートになります（`.github/workflows/release.yml`）。

## [Unreleased]

## [0.1.1] - 2026-12-24

ほかの人がはじめて入れても迷わないようにした版です。

### 追加

- 初めて開いたとき、一覧が自動で開く。動いている間にもう一度アプリを開いても一覧が出る
- メニューバーがいっぱいでアイコンが隠れているとき（ノッチの裏など）は、`⌃⌥P` やアプリを開き直す操作で、一覧を独立したウィンドウに出す
- `config.toml` が無いとき、アプリの daemon は「まとめを作る」「Approve」などのボタンが入った設定（`examples/config.starter.toml`）で動く。押したときだけ動くもので、自動でレビューやコメントはしない

### 変更

- `examples/rules.toml` を架空の名前の例に差し替え、そのままコピーしても何も自動で進まないようにした

### 修正

- `gh` から返事が来ないと PR の取得が止まったままになっていた。60 秒で打ち切り、エラーを出して次の取得でやり直す

## [0.1.0] - 2026-12-23

最初のリリースです。

### できること

- **一覧**: 自分宛てのレビュー依頼、自分の PR、アサインされた PR を GitHub から集め、状態（新着 / 要判断 / CI 失敗 / コンフリクト / 再レビュー / Approve 待ち など）と「自分の番か」を出す
- **ルール**: `rules.toml` で「この作者 / リポジトリ / ラベルの PR はこう進める」（ask / comment_only / comment_then_approve / approve_always）を決め、見直し日を付けられる
- **フック**: `on_new_pr` / `on_poll` / `on_remove` / `on_status_change` と `[[actions]]`、`when` で種類・状態・方針・ルール・オートマージで絞れる
- **Claude のまとめ → 判定**: `auto-review` が読み取り専用でレビューしてまとめを作り、アプリで読んで Approve / まとめ付き Approve / コメント / 見送り / インラインコメントを選んで送る
- **自動レビュー**: 方針が自動の PR は、新着時と状態変化時に Claude が見てコメントか Approve を 1 件だけ送る
- **オートマージ**: 自分の PR で GitHub のオートマージを ON / OFF
- **daemon**: ポーリングとフックを 1 か所で動かし、Unix ソケットで TUI とアプリに配る
- **TUI**: 4 タブ、時間とまとめありの絞り込み、アクションとルール追加のメニュー
- **macOS メニューバーアプリ**: 自分の番の件数、通知、グローバルショートカット（⌃⌥P）、まとめ画面、ボタンを押してから終わるまでの実行中表示、daemon とスクリプトを同梱

### 配布について

- アプリは Apple の公証を受けていません。初回は `xattr -dr com.apple.quarantine /Applications/GhReviewWatcherBar.app` か、システム設定の「このまま開く」で許可してください（README の「インストール」）
- ライセンスは MIT です
