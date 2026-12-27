# Changelog

リリースごとの変更です。書式は [Keep a Changelog](https://keepachangelog.com/ja/1.1.0/)、
版の付け方は [Semantic Versioning](https://semver.org/lang/ja/) に沿います。
`vX.Y.Z` のタグを打つと、その版の節がリリースノートになります（`.github/workflows/release.yml`）。

## [Unreleased]

### 追加

- `gh-review-watcher open <url>` と `gh-review-watcher copy <文字>`。設定例の `open` と `pbcopy` をこれに置き換え、同じ `config.toml` を macOS と Linux で使えるようにした（これまでの書き方も macOS ではそのまま動く）
- `gh-review-watcher service install`（Linux）。daemon を systemd のユーザーサービスとして登録し、ログイン時に自動で起動する。`uninstall`、`start`、`stop`、`restart`、`status` もある
- Linux では、新しいレビュー依頼、自分の番になった状態変化、自動で進めたものを daemon がデスクトップの通知で知らせる。クリックで PR を開く。`[notify] desktop = false` で止められる
- Linux 用の `install.sh`。`~/.local` に入れて daemon の常駐まで済ませる。管理者権限は要らず、SteamOS でも使える。`--with-tools` で `gh` と `jq` も入れる
- Nix の package に、まとめや判定のスクリプトと、`gh`、`jq` を含めた。`config.toml` が無ければ starter の設定で動く
- Linux 用の画面アプリ `gh-review-watcher-gui`。4 つのタブ、検索と絞り込み、キー操作、トレイの件数、daemon の状態と起動・停止、まとめと指摘、PR の説明、`[[actions]]` のボタン、ルールの追加、指摘を選んで送るインラインコメントがある。`install.sh` と Nix で入り、アプリのメニューに出る。トレイのメニューからログイン時の起動も選べる

### 変更

- Linux の配布ファイルを静的リンクにし、ディストリビューションの glibc の版によらず動くようにした
- Linux では、動作のログを `/tmp` ではなく `~/.local/state/gh-review-watcher/gh-review-watcher.log` に書く
- 足りない道具（`gh`、`jq`）の案内を OS に合わせる

### 修正

- Linux の TUI で、`[on_select]` が無いときに `Enter` でブラウザが開かなかった

## [0.1.4] - 2026-12-25

### 追加

- まとめがまだ無い PR では、まとめ画面に GitHub の説明（Description）、変更の大きさ、ブランチ、変更ファイルを出す
- 最初から入っている設定（`examples/config.starter.toml`）に、まとめを作る前でも押せる「まとめなしで Approve」を足した。自分の `config.toml` を使っている場合は、同じ `[[actions]]` を足すと出る

## [0.1.3] - 2026-12-25

### 追加

- 一覧を文字（番号・作者・リポジトリ・タイトルなど、`/`）、作者、リポジトリで絞り込める

### 変更

- 一覧の行で PR 番号と作者を先頭に置き、省略せずに出す

## [0.1.2] - 2026-12-25

### 修正

- 自動の方針の PR で「まとめを作る」をしても、Approve などの判定ボタンが出なかった。まとめが送られていなければ「要判断」にする
- 自動レビューの直後に push された PR や、一覧からいったん外れて戻った PR が「自動進行中」のまま止まっていた。まだ見ていないコミットがあれば自動レビューをもう一度走らせる（daemon の起動時にも、止まっていた分を拾う）
- まとめ画面の大きいボタンが、設定の先頭の操作（Rebase など）になることがあった。まとめが無ければ「まとめを作る」、あれば Claude のおすすめにし、どちらも無ければメニューを開くだけにする

## [0.1.1] - 2026-12-24

ほかの人がはじめて入れても迷わないようにした版です。

### 追加

- 初めて開いたとき、一覧が自動で開く。動いている間にもう一度アプリを開いても一覧が出る
- メニューバーがいっぱいでアイコンが隠れているとき（ノッチの裏など）は、`⌃⌥P` やアプリを開き直す操作で、一覧を独立したウィンドウに出す
- `config.toml` が無いとき、アプリの daemon は「まとめを作る」「Approve」などのボタンが入った設定（`examples/config.starter.toml`）で動く。押したときだけ動くもので、自動でレビューやコメントはしない
- 一覧の左下に daemon の状態（接続中 / 切断 / 停止中 / 取得に失敗 / 取得が止まっています など）を出し、そこから再接続・再起動・起動・停止・ログを開くを選べる

### 変更

- `examples/rules.toml` を架空の名前の例に差し替え、そのままコピーしても何も自動で進まないようにした
- 「daemon を動かす」のチェックボックスをやめ、上の状態表示にまとめた
- まとめ画面のボタンを 1 つにまとめた。押すと Claude のおすすめを実行し、ほかの操作は横のメニューから選ぶ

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
