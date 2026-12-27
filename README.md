# gh-review-watcher

GitHub上の自分に関係するPR（レビュー依頼・レビュー済み・自分のPR・アサイン）をポーリングで監視し、状態ごとに見せる macOS メニューバーアプリと TUI。Claude Code にレビューのまとめを作らせ、それを見て判定を送ることもできる。

すぐ使うなら [インストール](#インストール) へ。

## 機能

- GraphQL（`gh api graphql`）の 4 つの検索を並べて投げ、4 種類の PR を取得（各検索は更新が新しい順に 30 件。GitHub が時間切れ〔HTTP 502〕を返したら 15 件、8 件と減らして取り直す）
  - レビュー依頼（`review-requested:<自分>`）
  - レビュー済みで、まだ開いている他人の PR（`reviewed-by:<自分>`）
  - 自分の PR（`author:<自分>`）
  - アサイン（`assignee:<自分>`）
- PR ごとに状態（新着・再レビュー・作者待ち・CI 失敗・マージ待ちなど）を判定して表示
- 「今やること」「レビュー依頼」「自分の PR」「自動で進めたもの」の 4 タブ。PR のタブは自分の番の PR が上に来る
- `rules.toml` で「この人・このリポジトリの PR はどこまで自動で進めるか」を決め、`R` で TUI からルールを足せる
- 新規PR検出時に任意のコマンドを実行（macOS通知、zellijペイン起動など）
- Enter押下で選択PRに対するアクション実行
- 時間ベースのフィルタ（All / 24h / 7d）でアクティブなPRに絞り込み
- リフレッシュ中のインジケーター表示
- `gh-review-watcher daemon` で常駐させ、TUI とメニューバーアプリはそこにつなぐだけにできる

## キーバインド

| キー | アクション |
|------|-----------|
| `q` | 終了 |
| `j` / `k` | 上下移動 |
| `Enter` | 選択PRのアクション実行 (`[on_select]`) |
| `a` | 手動アクションメニューを開く (`[[actions]]`) |
| `r` | 今すぐ取り直す（フックや状態の保存も通常のポーリングと同じく行う） |
| `1` / `2` / `3` / `4` | タブ切り替え（今やること / レビュー依頼 / 自分の PR / 自動で進めたもの） |
| `R` | 選択中のレビュー依頼に合わせてルールを追加（この作者 / このリポジトリ / このラベル → 方針。見直し日は 30 日後） |
| `Tab` | フィルタ切り替え (All → 24h → 7d) |
| `s` | Claude のまとめがある PR だけにする（もう一度で戻す） |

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
command = "gh-review-watcher open {url}"

# 手動アクション: `a` でメニューを開き、選択中PRに対して実行
[[actions]]
name = "Rebase"
command = "gh pr update-branch {number} -R {repo} --rebase"

[[actions]]
name = "Approve"
command = "gh pr review {number} -R {repo} --approve"

[[actions]]
name = "Copy URL"
command = "gh-review-watcher copy {url}"
```

### 状態

| 種別 | id | 表示 | 決め方 |
|------|----|------|--------|
| レビュー | `new` | 新着 | 依頼中で、自分のレビューがまだ無い |
| レビュー | `rereview` | 再レビュー | 自分のレビューの後に再依頼が来たか、push があった |
| レビュー | `auto` | 自動進行中 | 新着・再レビューのうち、ルールの方針が `ask` 以外のもの |
| レビュー | `reviewing` | レビュー中 | 新着・再レビューのうち、Claude の判定ファイルが `"state": "reviewing"` |
| レビュー | `decide` | 要判断 | 新着・再レビューのうち、今の head に対する Claude の判定が届いている。自動の方針でも、判定があるのに送られていなければこれになる |
| レビュー | `waiting_author` | 作者待ち | 自分の最新レビューがコメント・変更依頼で、その後 push が無い |
| レビュー | `approved` | Approve 済み | 自分の最新レビューが Approve で、その後 push が無い |
| レビュー | `skipped` | 見送り | 新着・再レビューのうち、今の head の判定ファイルが `"state": "skipped"`（まとめを見て「見送り」にした）。次の push で元に戻る |
| 自分 | `draft` | 下書き | draft |
| 自分 | `action` | 要対応 | 今の head への変更依頼があるか、未解決スレッドの最後が他人 |
| 自分 | `ci_failed` | CI 失敗 | 最新 commit のチェックが FAILURE / ERROR |
| 自分 | `conflict` | コンフリクト | base とコンフリクト |
| 自分 | `ready` | マージ待ち | Approve 済みでチェックも通っている（チェックが無い場合も含む） |
| 自分 | `waiting_review` | レビュー待ち | 上のどれでもない |

アサインだけの PR には状態がありません。`skipped` / `auto` / `reviewing` / `decide` は、新着・再レビューをこの順で細かくしたものです。「今やること」タブには新着・再レビュー・要判断・要対応・CI 失敗・コンフリクトが出ます。

### 自動化ルール（rules.toml）

`~/.config/gh-review-watcher/rules.toml`（`config.toml` と同じ場所）で、レビュー依頼ごとの自動化の方針を決めます。ファイルは毎ポーリングで変更を確認して読み直します。読めないときは前のルールのまま動き、画面下に警告を出します。例は [examples/rules.toml](examples/rules.toml) です。

| policy | 動き |
|--------|------|
| `ask` | レポートを出して、どうするか聞く（標準） |
| `comment_only` | 指摘があればまとめコメントを投稿し、Approve するかは聞く |
| `comment_then_approve` | 指摘があればまとめコメントを投稿。must が無ければ Approve、must があれば直るのを待って Approve |
| `approve_always` | must があっても Approve |

- 条件は `author`、`repo`（glob）、`labels`、`title`（正規表現）、`draft`、`paths`（変更ファイルの glob。先頭 100 ファイルまで）です。
- 同じ表の中の条件は AND、`any = [{...}, {...}]` の中は OR です。
- `[[guards]]` が最優先で、当たったら必ず `ask` になります。次に `[[rules]]` を上から見て、最初に当たったものを使います。どれにも当たらなければ `[defaults] policy` を使います。
- `review_by = 2027-01-15` を過ぎたルールは、一覧で黄色の `!` 付きになり、画面下にも出ます。ルール自体は効き続けます。
- ルールが当たるのはレビュー側の PR だけです。自分の PR やアサインだけの PR には当たりません。
- 方針そのものは表示とフックの絞り込み（`when = { policy = [...] }`）に使います。実際にコメントや Approve をするのはフックのコマンドです。例として [examples/scripts/auto-review.sh](examples/scripts/auto-review.sh) があります（下の「自動レビュー」）。
- `R` で足したルールは `rules.toml` の末尾に追記されます（既存のルールが優先）。

### 自動レビュー（auto-review）

[examples/config.toml](examples/config.toml) では、方針が `ask` 以外の依頼に `auto-review` を走らせます。

```toml
[[on_new_pr]]
name = "auto-review"
when = { policy = ["comment_only", "comment_then_approve", "approve_always"] }
command = "auto-review '{repo}' '{number}' '{policy}' '{rule}' >> /tmp/gh-review-watcher-auto.log 2>&1"

# 作者が直して push した、ルールを足して新しく当たった → もう一度
[[on_status_change]]
name = "auto-rereview"
when = { kind = "review", to = "auto" }
command = "auto-review '{repo}' '{number}' '{policy}' '{rule}' >> /tmp/gh-review-watcher-auto.log 2>&1"
```

- Claude には PR の情報と差分のファイルだけを渡し、使えるツールは Read / Grep / Glob に限ります。Bash も GitHub への書き込みも許可しません（`--dangerously-skip-permissions` は使いません）。
- GitHub へ書くのはスクリプト自身の `gh api` だけで、内容はレビュー 1 件（COMMENT か APPROVE）です。Approve はレビューした commit に固定し、レビュー中に head が動いたら書かずに 1 回だけやり直します。
- `to = "auto"` のフックは、状態が「自動進行中」のまま新しいコミットが来たときや、daemon の起動時に見ていないコミットが残っていたときも走ります（同じコミットには 1 回だけ）。
- must があれば COMMENT のレビューになるので、依頼は外れて「作者待ち」になります。作者が push すると「自動進行中」に戻り、`auto-rereview` でもう一度見ます。
- 判定は判定ファイルに書き、行った操作は `gh-review-watcher record-action` で記録します。記録は「自動で進めたもの」タブに出ます。

```sh
gh-review-watcher record-action <owner/repo> <number> <action> [--policy P] [--rule R] [--sha SHA] [--note TEXT]
```

### PR まとめ → 判定

方針が `ask` の依頼（自分で判断するもの）は、Claude にまとめだけ作らせて、メニューバーアプリで読んでからボタンで判定できます。[examples/config.toml](examples/config.toml) の設定です。

1. **まとめを作る**: `auto-review <repo> <番号> report` は、上の自動レビューと同じく読み取り専用で Claude にレビューさせ、判定ファイルとコメント本文（`reviews/<key>.md`）を書きます。GitHub には何も書きません。終わると状態が「要判断」になります。例では手動の `[[actions]]`「まとめを作る」で走らせます（`on_new_pr` で自動にする例もコメントで入っています）。
2. **読む**: アプリで行をクリック（または `Enter` / `Space`）してまとめを開きます。要約、must / want / nit の指摘（ファイル:行のリンクはレビューした commit 固定）、判定ボタンが出ます。
3. **判定**: ボタンは `submit-review <repo> <番号> <approve|approve_comment|comment|skip>` を呼びます。送るのはレビュー 1 件で、まとめた commit に固定します。まとめの後に push されていたら送らずに止まります。`skip`（見送り）は何も送らず、その head の間は「今やること」から外します。

4. **インラインで送る**: まとめ画面の「指摘を選んでインラインコメントで送る…」で、指摘ごとにチェックを付け、文面を直して、コメント / 変更依頼 / Approve のレビュー 1 件で送れます（must と want が最初から選ばれています）。`[submit_review]` の `command` に下書き `{"sha", "event", "body", "comments": [{"path", "line_start", "line_end", "body"}]}` が stdin で渡ります。例の `submit-review <repo> <番号> inline` は、行を PR の差分と突き合わせ、差分に出ていない行の指摘は本文の「差分外の指摘」に回します（差分の外にインラインコメントを付けると GitHub がレビューごと断るため）。書きかけはアプリを閉じるまで残ります。

```toml
[submit_review]
command = "submit-review '{repo}' '{number}' inline >> /tmp/gh-review-watcher-auto.log 2>&1"
```

判定ボタンは `[[actions]]` で、PR ごとに出るかは `when` で決まります（daemon が PR ごとに計算してアプリに渡します）。例では `status = "decide"` にしているので、まとめがその head のものの間だけ出ます。`recommend = ["approve"]` のように書いておくと、判定ファイルの `recommend` がそれに当たるボタンが色付きになります。まとめを作るアクションは `auto-review ... report` を呼ぶものが自動で選ばれます（別のコマンドなら `recommend = ["summary"]` を付けます）。`report` のときの `recommend` は、must があれば `comment`、指摘があれば `approve_comment`、無ければ `approve` です。

### オートマージ

一覧は PR ごとに GitHub のオートマージが ON かを取ってきて、TUI ではタイトルの前に `auto-merge`、アプリでは「自動マージ」の印を出します。ON / OFF にするボタンは `[[actions]]` で、例の [examples/config.toml](examples/config.toml) では自分の PR に「オートマージを ON」、ON の PR に「オートマージを OFF」が出ます（`when = { auto_merge = false }` / `true`）。中身は [examples/scripts/auto-merge.sh](examples/scripts/auto-merge.sh) で、ON は押したときの commit に固定します。もう条件がそろっている PR は、その場でマージされることがあります（gh の仕様）。リポジトリの設定で「Allow auto-merge」が OFF だと ON にできません。

### Claude の判定ファイル

レビューのフックが `~/.local/state/gh-review-watcher/reviews/<owner>-<repo>-<番号>.json` を書くと、一覧の状態と Verdict 列に反映されます。

```json
{"state": "done", "reviewed_sha": "<head の SHA>", "must": 1, "want": 2, "nit": 0,
 "recommend": "comment", "report": "https://...", "summary": "総括 1〜2 文"}
```

- 始めに `"state": "reviewing"` で書いておくと「レビュー中」、終わったら `"done"`（省略時も done）で「要判断」になります。
- `reviewed_sha` が今の head と違う判定は古いものとして扱い、要判断にはしません。
- `must` / `want` / `nit` は件数でも、指摘の配列でもかまいません。配列の要素は `{"severity", "title", "path", "line_start", "line_end", "problem", "impact", "suggestion"}` で、アプリのまとめ画面に出ます。
- `"state": "skipped"` は「見送り」です（`submit-review ... skip` が書きます）。

### フックの種類

`on_new_pr`・`on_poll`・`on_remove` の対象は、これまでどおり**レビュー依頼とアサインの PR だけ**です。自分の PR やレビュー済みの PR が一覧に増えても、これらが走るタイミングは変わりません。`on_status_change` だけは全種別の PR が対象です。

| フック | タイミング | 対象 |
|--------|-----------|------|
| `[[on_new_pr]]` | 新しいレビュー依頼を検出した時 | 検出されたPR |
| `[[on_poll]]` | 毎ポーリング（PRごとに1回） | 依頼中の全PR |
| `[[on_remove]]` | レビュー依頼・アサインから外れた時（マージ・クローズ・レビュー提出・依頼解除等） | 外れたPR |
| `[[on_status_change]]` | 前回のポーリングから状態が変わった時 | 状態が変わったPR（自分の PR も含む） |
| `[on_select]` | Enter押下時（既定の1アクション） | 選択中のPR |
| `[[actions]]` | `a` で開くメニュー（GUI は右クリック）から選択実行（複数可）。コマンドが終わったらすぐ取り直し、10 秒後にもう一度取り直す（GitHub の検索への反映が遅れることがあるため） | 選択中のPR |

### デスクトップの通知（Linux）

Linux では、新しいレビュー依頼、自分の番になった状態変化、自動で進めたものを daemon がデスクトップの通知で知らせます。設定は要りません。通知をクリックすると PR を開きます。macOS ではメニューバーアプリが同じ通知を出します。

```toml
[notify]
desktop = false   # 通知を止める（自分のフックで通知するときなど）
```

SteamOS のゲームモードのように通知を出す場所が無いときは、何もしません。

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
| `policy` | rules.toml の方針（`ask` など） |
| `rule` | rules.toml のルール・ガードの id |
| `auto_merge` | `true` で GitHub のオートマージが ON の PR だけ、`false` で OFF の PR だけ（リストではなく真偽値） |

値は 1 つなら文字列でも書けます（`kind = "review"`）。`status` は `to`、`prev_status` は `from` とも書けます。

知らない値を書くと起動時に警告します（そのままでは一度も当たらないため）。

### 状態の保存

既知の PR、状態、`on_poll` を実行済みの PR、状態変化の履歴を SQLite に保存します。場所は `$XDG_STATE_HOME/gh-review-watcher/state.db`（未設定なら `~/.local/state/gh-review-watcher/state.db`）です。

- 止めている間に来たレビュー依頼も、次に起動したときに `on_new_pr` が走ります。
- 再起動しても、同じ PR に `on_poll` がもう一度走ることはありません。
- 初めて起動したとき（DB が空のとき）は、今開いている PR を既知として記録するだけで、フックは走りません。
- 保存をやり直したいときは `state.db` を消してください。

### 常駐（daemon）

`gh-review-watcher daemon` で、ポーリングとフックだけを行うプロセスを常駐させられます。TUI は起動時に daemon のソケットにつながればそこから状態を受け取り、自分ではポーリングしません（ステータス行に `[daemon]` と出ます）。つながらなければ今までどおり自分でポーリングします（`[単体]`）。

- ソケットは `$XDG_STATE_HOME/gh-review-watcher/daemon.sock`（未設定なら `~/.local/state/gh-review-watcher/daemon.sock`）。権限は 0600 で、1 行 1 JSON のメッセージをやり取りします（型は `crates/ghrw-proto`）。
- daemon は 1 つしか起動できません。2 つ目は「another daemon is already listening」で終了します。
- TUI の `r`・`a`・`R` は daemon に送られ、daemon 側で実行されます。daemon が落ちても TUI は 3 秒ごとにつなぎ直します。
- daemon があっても自分でポーリングしたいときは `gh-review-watcher --standalone`。
- フックは daemon の環境で動きます。launchd から起動した daemon には `ZELLIJ` などの端末の環境変数が無いので、zellij のペインを開くフックはそのままでは動きません。TUI を `--standalone` で使うか、フックの中で `zellij --session <名前>` のように相手を指定してください。

macOS でログイン時に起動するには、launchd の plist を書き出して登録します。

```bash
gh-review-watcher daemon --print-launchd-plist > ~/Library/LaunchAgents/io.github.edv4h.gh-review-watcher.plist
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/io.github.edv4h.gh-review-watcher.plist
# 止める
launchctl bootout gui/$(id -u)/io.github.edv4h.gh-review-watcher
```

plist には今の `PATH` を書き込むので、`gh` や `claude` が見える端末で実行してください。launchd から起動したときの標準出力・標準エラーは `~/.local/state/gh-review-watcher/daemon.out.log` と `daemon.err.log` に、動作のログはこれまでどおり `/tmp/gh-review-watcher.log` に出ます（Linux では `~/.local/state/gh-review-watcher/gh-review-watcher.log`）。

Linux では、systemd のユーザーサービスとして登録します。管理者権限は要りません。

```bash
gh-review-watcher service install     # 登録して起動。ログイン時にも自動で起動する。版を上げたあとももう一度実行する
gh-review-watcher service status      # 動いているか、最後にいつ取得したか
gh-review-watcher service restart     # config.toml を変えたとき
gh-review-watcher service uninstall   # 止めて登録を外す（設定と記録は残る）
```

- 登録先は `~/.config/systemd/user/gh-review-watcher.service` です。全部ホームディレクトリの中なので、SteamOS のようにシステム領域が読み取り専用の OS でも使えます。
- 起動時にログインシェル（`$SHELL -l -i`）から `PATH` を読み、`~/.local/bin` も探すので、`gh`、`claude`、`jq` は端末と同じように見つかります。
- フックやボタンのコマンドには、実行するときのデスクトップの環境変数（`DISPLAY`、`WAYLAND_DISPLAY` など）を渡します。daemon がデスクトップより先に起動していても、ブラウザを開けます。
- まとめの作成などが実行中のときは、一緒に止まるので `stop`、`restart`、`install`、`uninstall` を断ります。止めてよければ `--force` を付けてください。
- 起動できないときは `journalctl --user -u gh-review-watcher` を見てください。
- `<prefix>/bin` に置いたバイナリは、`<prefix>/share/gh-review-watcher/scripts` があればそのスクリプトを先に使い、`config.toml` が無ければ [examples/config.starter.toml](examples/config.starter.toml) の内容で動きます。

### 画面アプリ（Linux）

`gh-review-watcher-gui` は、daemon につなぐ Linux 用のウィンドウです。`install.sh` か Nix で入れると、アプリのメニューに「gh-review-watcher」が出ます。

- メニューバーアプリと同じ 4 タブ、時間、「まとめあり」、検索（`/`）、作者とリポジトリの絞り込みがあります。並び順も同じです。
- パネルのトレイに「今やること」の件数が出ます。クリックで一覧を開閉します。ウィンドウを閉じてもトレイに残り、トレイの無いデスクトップでは終了します。
- トレイのメニューの「ログイン時に起動する」で、ログインしたときにトレイだけで起動します（`~/.config/autostart` に登録します）。
- 行のクリックか `Enter`、`Space` で、その PR のまとめ（Claude の要約と指摘）を開きます。まとめが無ければ、PR の説明、変更行数、変更ファイルが出ます。`Esc` か `Space` で一覧に戻ります。アサインされた PR のクリックは `[on_select]` で、まとめの画面は右クリックで開きます。
- まとめの画面の下のボタンで、Claude のおすすめか「まとめを作る」を実行します。ほかの `[[actions]]` は隣の「ほかの操作」から選べます。実行中はボタンの代わりにそう出ます。ルールの追加（この作者 / このリポジトリ / このラベル → 方針。見直し日は 30 日後）もここでできます。
- `[submit_review]` があれば、「ほかの操作」の「指摘を選んでインラインコメントで送る…」で、送る指摘を選び、文面を直して、コメント / 変更依頼 / Approve のどれかで 1 つのレビューとして送れます。`Esc` でまとめに戻っても、書きかけは画面アプリを終了するまで残ります。
- `o` で `[on_select]` を実行し、無ければブラウザで PR を開きます。`j` / `k`（↑↓）、`1`〜`4`、`Tab`、`s`、`r` も TUI と同じです。
- 明るい表示と暗い表示は、デスクトップの設定に合わせます。
- 左下に daemon の状態が出ます。クリックすると「再接続」「起動」「再起動」「停止」「ログを開く」が選べます。起動と停止には `gh-review-watcher service` を使います。
- `gh-review-watcher-gui --toggle` で一覧を開閉できます。デスクトップのショートカットに割り当てて使います（KDE では「システム設定」→「ショートカット」→ gh-review-watcher の「一覧を開く／閉じる」）。`--tray` はトレイだけで起動します。
- 通知は daemon が出します（上の「デスクトップの通知（Linux）」）。

### メニューバーアプリ（macOS）

`gui/macos` に、daemon につなぐ SwiftUI のメニューバーアプリがあります（macOS 13 以降）。daemon が動いていることが前提です。

- メニューバーに「今やること」の件数が出ます。開くと TUI と同じ 4 タブ（今やること / レビュー依頼 / 自分の PR / 自動）で、自分の番の PR が上に来ます。
- 行のクリック（または Enter）で、その PR のまとめを開きます（まとめがまだ無ければ、PR の説明（Description）、変更行数、ブランチ、変更ファイルと、「まとめを作る」などのボタンが出ます）。アサインされた PR はまとめが無いので、従来どおり `[on_select]` を実行します。`o` で `[on_select]` を実行し（無ければブラウザで PR を開く。TUI の Enter と同じ）、右クリックで「on_select を実行」、「ブラウザで開く」、「まとめを見る」、その PR に出せる `[[actions]]` の実行、ルールの追加（この作者 / このリポジトリ / このラベル → 方針。見直し日は 30 日後）ができます。
- 「全部 / 24h / 7d」で更新された時間で絞れます（TUI の `Tab`）。「まとめあり」（`s`）で Claude のまとめがある PR だけにできます（TUI も `s`）。メニューバーの件数は絞りません。
- その下の検索欄（`/`）で、番号・作者・リポジトリ・タイトル・ラベル・状態の文字で絞れます。空白で区切ると全部に合うものだけになり、`#123` は番号だけを見ます。隣の「作者」「リポジトリ」（行の右クリックからも）で 1 つに絞れます。`Esc` か「解除」で外れます。
- キー操作はほぼ TUI と同じです: `j` / `k`（↑↓）で移動、`Enter` でまとめ、`o` で on_select、`1`〜`4` でタブ、`Tab` で時間の絞り込み、`r` で取り直し。TUI の `a` と `R` は右クリックのメニューにあります。
- クリック、`Enter`、`Space`、行の「まとめ」ボタンのどれでも、その PR のまとめ（Claude の要約と指摘）を開きます。下のボタンを押すと、まとめがまだ無ければ「まとめを作る」、あれば Claude のおすすめを実行し、右の「⌄」からほかの操作を選べます。どちらも無ければ、押すとメニューが開きます。`[submit_review]` があれば、指摘を選んでインラインコメントで送る画面にもここから進めます。`Esc` / `Space` で一覧に戻ります（インラインの画面では文字入力のため `Esc` だけ）。詳しくは上の「PR まとめ → 判定」。
- メニューバーがいっぱいでアイコンが隠れているとき（ノッチの裏など）は、`⌃⌥P` を押すか、Finder や Spotlight からアプリをもう一度開くと、一覧が独立したウィンドウで出ます。`Esc` で閉じます。
- どこからでも `⌃⌥P` で一覧を開閉できます（アクセシビリティの許可は要りません）。開いたらそのまま `j`/`k` や `Enter` が効きます。キーは `defaults write io.github.edv4h.gh-review-watcher.bar hotkey "cmd+shift+p"` のように変えられます（`cmd` `ctrl` `opt` `shift` と英字・数字・`space`。修飾キーが 1 つは必要）。変えたらアプリを起動し直してください。ほかのアプリが使っているキーなら、一覧の下にそう出ます。
- ボタン（`[[actions]]` とインラインの「送る」）を押すと、そのコマンドが終わるまで行とまとめ画面にくるくるが出て、その PR のほかのボタンは押せなくなります。終わると自動で取り直します（daemon が snapshot の `running` で知らせます。同じボタンの二度押しは daemon が断ります）。
- 新しいレビュー依頼、自分の番になった状態変化、自動で進めたものを macOS の通知で知らせます。通知をクリックすると PR を開きます。
- 一覧の左下に daemon の状態が出ます。「接続中」のほか、「切断」、「停止中」、「取得に失敗」、「取得が止まっています」（つながっているのに、取得間隔 + 5 分を過ぎても取得が終わらない）などです。クリックすると「再接続」「再起動」「起動」「停止」「ログを開く」が選べます。切れたときは 3 秒ごとに自動でつなぎ直します。
  - 再起動と停止は、アプリの daemon のときだけ使えます。端末などで起動した daemon は、起動した場所で操作してください。
  - まとめの作成などが実行中のときは、一緒に止まるので先に確認します。

```bash
gui/macos/scripts/bundle.sh          # gui/macos/build/GhReviewWatcherBar.app を作る（Xcode か Command Line Tools と cargo が必要）
open gui/macos/build/GhReviewWatcherBar.app
```

cargo が mise 管理なら `mise exec rust@stable -- gui/macos/scripts/bundle.sh` です。

.app には daemon（`Contents/MacOS/gh-review-watcher`）と examples/scripts のスクリプト（`Contents/Resources/scripts/` に `.sh` を外した名前で）も入ります。

- 初めて開いたときは一覧が自動で開きます。ほかに daemon が動いていなければ、アプリの daemon を launchd に登録して動かします（ログイン時にも起動）。一覧の左下の状態から止めたり動かしたりできます。「許可待ち」と出たら、そこの「システム設定で許可する…」からログイン項目で許可してください。
- アプリの daemon は、起動時にログインシェル（`$SHELL -l -i`）から `PATH` を読むので、`gh`、`claude`、`jq` は端末と同じように見つかります。そのうえで、アプリの中の `Contents/MacOS` と `Contents/Resources/scripts` を前に足すので、`auto-review` などを `~/.local/bin` に置かなくても例の config.toml がそのまま動きます（置いてあっても、アプリの中のものが先に使われます）。
- `config.toml` が無ければ、アプリの daemon は [examples/config.starter.toml](examples/config.starter.toml) の内容で動きます。「まとめを作る」「Approve」など、押したときだけ動くボタンだけで、自動でレビューやコメントはしません。`config.toml` を作ったら、そちらだけを使います（左下の状態から「再起動」すると反映）。
- 自分で `gh-review-watcher daemon` を動かしたい（開発中など）ときは、左下の状態から「停止」してください。両方は動かせません（ソケットが 1 つなので）。
- ログは `/tmp/gh-review-watcher.log`（動作）と `/tmp/gh-review-watcher-daemon.err.log`（launchd の標準エラー）です。

通知と「ログイン時に起動」は .app から起動したときだけ使えます（`swift run --package-path gui/macos` でも動きますが、この 2 つは無効です）。署名はこの Mac 用のアドホック署名なので、ほかの Mac に配るものではありません。

### ブラウザで開く・コピーする

設定のコマンドでは `gh-review-watcher open <url>` と `gh-review-watcher copy <文字>` が使えます。OS ごとの違いを吸収するので、同じ `config.toml` を macOS と Linux の両方で使えます。

| | macOS | Linux |
|---|---|---|
| `open` | `open` | `xdg-open`、だめならデスクトップの portal（画面の環境変数が無い daemon からは portal） |
| `copy` | `pbcopy` | `wl-copy`、`xclip`、`xsel`、KDE の Klipper のうち使えるもの |

`open` が開くのは `http://` と `https://` だけです。フックやボタンのコマンドからは、`gh-review-watcher` が PATH に無くても呼べます。これまでの `open {url}` や `pbcopy` も macOS ではそのまま動きます。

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
| `{policy}` | rules.toml で決まった方針（レビュー側の PR のみ。ほかは空） |
| `{rule}` | 方針を決めたルール・ガードの id（当たらなければ空） |

### 設定例

はじめは、手動のボタンだけの [examples/config.starter.toml](examples/config.starter.toml) がおすすめです。[examples/config.toml](examples/config.toml) には、macOS + Zellij + Claude Code を使ったPRレビュー自動化の設定例があります。

## インストール

### GitHub Releases（macOS のメニューバーアプリ）

[Releases](https://github.com/EdV4H/gh-review-watcher/releases) の `GhReviewWatcherBar-<版>.zip` を落として展開し、`GhReviewWatcherBar.app` を「アプリケーション」に入れます。中に daemon と examples/scripts のスクリプトが入っています（Apple Silicon / Intel 両対応）。

このアプリは Apple の公証を受けていない（アドホック署名）ので、そのままだと macOS が開くのを止めます。次のどちらかで許可してください。

```bash
# ダウンロードの印（quarantine）を外す。中の daemon やスクリプトもこれで動く
xattr -dr com.apple.quarantine /Applications/GhReviewWatcherBar.app
```

または、一度開こうとして止められたあと、システム設定 › プライバシーとセキュリティ の下の「このまま開く」を押します。

初めて開くと一覧が出ます。daemon も自動で常駐します。動いているかは一覧の左下の「接続中」で分かります（上の「メニューバーアプリ」）。事前に `gh auth login` を済ませ、まとめや自動レビューを使うなら Claude Code（`claude`）と `jq` も入れておいてください。足りないものはアプリの一覧の下に出ます。

設定ファイルは無くても使えます。変えたいときは、[examples/config.starter.toml](examples/config.starter.toml) を `~/.config/gh-review-watcher/config.toml` にコピーして編集してください。作者やリポジトリごとの自動化は、同じ場所の `rules.toml` です。例は [examples/](examples/) にあります（Releases の CLI の tar にも入っています）。

新しい版に上げるときは、アプリを終了してから .app を入れ替えて `xattr` をもう一度実行し、開いたら一覧の左下の状態から「再起動」してください（それまでは前の版の daemon が動き続けます。v0.1.0 から上げるときも同じです）。

### Linux（SteamOS を含む）

v0.2.0 以降の x86_64 版を `~/.local` に入れ、daemon の常駐と、[画面アプリ](#画面アプリlinux)のメニューへの登録まで済ませます。管理者権限は要りません。

```bash
curl -fsSL https://raw.githubusercontent.com/EdV4H/gh-review-watcher/master/install.sh | bash -s -- --with-tools
gh auth login            # まだなら
gh-review-watcher        # 端末で一覧を開く。アプリのメニューの「gh-review-watcher」は画面アプリ
```

- `--with-tools` は、`gh` と `jq` が無いときに公式の配布ファイルを `~/.local/bin` に入れます。まとめを作るには [Claude Code](https://code.claude.com/docs/en/setup) も入れてください。
- `config.toml` が無ければ、[examples/config.starter.toml](examples/config.starter.toml) の内容で動きます。
- 新しい版に上げるときは、同じコマンドをもう一度実行します。画面アプリを開いていたら、終了して開き直してください。
- 消すときは `bash -s -- --uninstall` を付けます（設定と記録は残ります）。
- ほかに `--version X.Y.Z` と `--no-service` があります。

#### SteamOS

デスクトップモードの Konsole で上のコマンドを実行します。全部ホームディレクトリに入るので、`steamos-readonly disable` や `pacman` は使いません。

ゲームモードにしているときに `gh がログインしていません` となって取得できない場合は、OS の鍵束が開いていないことが原因かもしれません。`gh auth login --insecure-storage` でログインし直すと、トークンを `~/.config/gh/hosts.yml` に平文で保存し、鍵束なしで読めます。

### GitHub Releases（CLI / TUI / daemon だけ）

macOS では `gh-review-watcher-<版>-macos-universal.tar.gz` を展開して、`gh-review-watcher` を PATH の通った場所に置きます。上と同じく `xattr -d com.apple.quarantine gh-review-watcher` が要ります。Linux の `-linux-x86_64.tar.gz` は、展開した中の `install.sh` でも入れられます。

### Nix Flake

```nix
# flake.nix の inputs に追加
gh-review-watcher = {
  url = "github:EdV4H/gh-review-watcher";
  inputs.nixpkgs.follows = "nixpkgs";
};
```

まとめや判定のスクリプトと、`gh`、`jq` も入っています。Linux では画面アプリ `gh-review-watcher-gui` も入ります。入れたあとに `gh-review-watcher service install` を実行すると常駐します。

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
| `crates/ghrw-core` | PR の取得（`github`、`gh api graphql`）、状態の判定（`status`）、自動化ルール（`rules`）、Claude の判定ファイル（`verdict`）、設定の読み込み、テンプレート展開とフック実行、ポーリングごとの差分判定（`poll`）、状態の保存（`store`、SQLite）、ポーリングのループ（`watcher`） |
| `crates/ghrw-proto` | daemon とクライアントの間でやり取りする JSON の型 |
| `crates/ghrw-daemon` | 常駐プロセス（Unix ソケットで状態とイベントを配信し、クライアントの依頼を実行） |
| `crates/ghrw-tui` | TUI（バイナリ名 `gh-review-watcher`。`daemon` サブコマンドもここから起動） |
| `gui/macos` | メニューバーアプリ（SwiftUI、Swift Package）。`GhrwKit` に通信の型・ソケット・並び順、`GhReviewWatcherBar` に画面 |

```bash
cargo test                              # 全 crate の単体テスト
swift test --package-path gui/macos     # メニューバーアプリ（macOS のみ）
```

通信の型は Rust（`crates/ghrw-proto`）と Swift（`gui/macos/Sources/GhrwKit/Protocol.swift`）の両方にあります。Rust のテストが `crates/ghrw-proto/fixtures/*.jsonl` を書き、Swift のテストがそれを読むので、片方だけ変えるとどちらかのテストが落ちます。型を変えたら `UPDATE_FIXTURES=1 cargo test -p ghrw-proto` で書き直してください。

## 前提条件

- [GitHub CLI (`gh`)](https://cli.github.com/) がインストール・認証済みであること

## ライセンス

[MIT](LICENSE)
