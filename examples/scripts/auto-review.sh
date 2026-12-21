#!/usr/bin/env bash
# auto-review <owner/repo> <number> <policy> [rule]
#
# rules.toml の方針（policy）に沿って、PR を自動でレビューして進める。
#   report               … まとめだけ作る（GitHub には書かない）。判定は人がアプリで
#                          submit-review.sh を使って行う。もう一度作るときは FORCE=1
#   ask                  … 何もしない（人が見る）
#   comment_only         … 指摘があればまとめコメント（COMMENT レビュー）。Approve は人が決める
#   comment_then_approve … must が無ければ Approve（指摘はその本文に入れる）。must があればコメントだけ
#   approve_always       … must があっても Approve（指摘は本文に入れる）
#
# 安全のため、Claude には読み取りのツール（Read / Grep / Glob）しか渡さない。
# Bash も GitHub への書き込みも許可しない。GitHub へ書くのはこのスクリプトの
# gh api だけで、書く内容は「レビュー 1 件（COMMENT か APPROVE）」に限る。
# Approve はレビューした commit に固定し、レビュー中に head が動いたら何もしない。
#
# 結果は gh-review-watcher が読む判定ファイルに書き、行った操作は
# `gh-review-watcher record-action` で記録する（TUI の「自動で進めたもの」）。
#
# まとめ（判定ファイルとコメント本文 <key>.md）は reviews/ に置く。本文の書式は
# 同じディレクトリの review-body.jq。
#
# 環境変数: AUTO_REVIEW_MODEL=sonnet などでモデルを選ぶ（速さと深さの調整）。
#           AUTO_REVIEW_PROMPT でレビュー観点のファイルを差し替える。
#
# 依存: gh（認証済み）、jq、claude（Claude Code）、gh-review-watcher（PATH 上）
set -euo pipefail

REPO="$1"
NUMBER="$2"
POLICY="$3"
RULE="${4:-}"

CLAUDE="${CLAUDE:-claude}"
# レビューに使うモデル（claude --model に渡す。例: sonnet / opus / haiku）。空なら Claude Code の既定
MODEL="${AUTO_REVIEW_MODEL:-}"
STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/gh-review-watcher"
REVIEWS_DIR="$STATE_DIR/reviews"
KEY="${REPO//\//-}-${NUMBER}"
VERDICT="$REVIEWS_DIR/$KEY.json"
BODY="$REVIEWS_DIR/$KEY.md"
LOCK="$REVIEWS_DIR/.$KEY.lock"
SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
PROMPT_FILE="${AUTO_REVIEW_PROMPT:-$SCRIPT_DIR/auto-review-prompt.md}"

log() { echo "[auto-review $(date '+%F %T')] $REPO#$NUMBER: $*" >&2; }

case "$POLICY" in
  report | comment_only | comment_then_approve | approve_always) ;;
  ask | "") log "policy=$POLICY: 何もしない"; exit 0 ;;
  *) log "知らない policy: $POLICY"; exit 2 ;;
esac

mkdir -p "$REVIEWS_DIR"
# kill -9 などで片付けられずに残ったロックは、30 分たったら外す
if [ -d "$LOCK" ] && [ -n "$(find "$LOCK" -maxdepth 0 -mmin +30 2>/dev/null)" ]; then
  log "古いロックを外します（$LOCK）"
  rmdir "$LOCK" 2>/dev/null || true
fi
if ! mkdir "$LOCK" 2>/dev/null; then
  log "別のレビューが実行中なのでやめる（$LOCK）"
  exit 0
fi
WORK="$(mktemp -d)"
mkdir "$WORK/pr" # Claude の作業ディレクトリ。材料だけを置く
STARTED=0 # 1 のあいだは判定ファイルが「レビュー中」
cleanup() {
  local code=$?
  # 終わるまでに判定を書けなかったら「レビュー中」を残さない（残すとアプリで止まって見え、
  # 次の push まで再実行もされない）。成功した道はどれも先に done を書いているので、
  # 終了コードは見ない（daemon ごと止めたときの SIGTERM では 0 で来る）。
  if [ "$STARTED" = 1 ] &&
    jq -e '.state == "reviewing"' "$VERDICT" >/dev/null 2>&1; then
    rm -f "$VERDICT"
    log "判定を書く前に終わったので「レビュー中」を取り消しました（exit $code）"
  fi
  rm -rf "$WORK"
  rmdir "$LOCK" 2>/dev/null || true
}
trap cleanup EXIT
trap 'log "失敗しました（${LINENO} 行目: ${BASH_COMMAND}）"' ERR

SHA="$(gh api "repos/$REPO/pulls/$NUMBER" --jq .head.sha)"

record() { # record <action> [note]
  gh-review-watcher record-action "$REPO" "$NUMBER" "$1" \
    --policy "$POLICY" --rule "$RULE" --sha "$SHA" --note "${2:-}" ||
    log "record-action に失敗（操作自体は済んでいる）"
}

if [ "${FORCE:-0}" != 1 ] && [ -f "$VERDICT" ] &&
  jq -e --arg sha "$SHA" '(.state // "done") == "done" and .reviewed_sha == $sha' "$VERDICT" >/dev/null 2>&1; then
  log "この head（${SHA:0:7}）はレビュー済みなのでやめる"
  exit 0
fi

jq -n --arg sha "$SHA" '{state: "reviewing", reviewed_sha: $sha}' >"$VERDICT"
STARTED=1

# --- Claude に渡す材料（読むだけ） ------------------------------------------
gh api "repos/$REPO/pulls/$NUMBER" \
  --jq '{title, body, author: .user.login, base: .base.ref, head: .head.ref, additions, deletions, changed_files}' \
  >"$WORK/pr/pr.json"
gh api -H "Accept: application/vnd.github.diff" "repos/$REPO/pulls/$NUMBER" >"$WORK/pr/pr.diff"

SCHEMA='{
  "type": "object",
  "properties": {
    "summary": {"type": "string", "description": "総括 1〜2 文（です・ます調）"},
    "findings": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "severity": {"type": "string", "enum": ["must", "want", "nit"]},
          "title": {"type": "string"},
          "path": {"type": "string"},
          "line_start": {"type": "integer"},
          "line_end": {"type": "integer"},
          "problem": {"type": "string"},
          "impact": {"type": "string"},
          "suggestion": {"type": "string"}
        },
        "required": ["severity", "title", "path", "line_start", "problem", "impact", "suggestion"]
      }
    }
  },
  "required": ["summary", "findings"]
}'

log "Claude でレビュー開始（${SHA:0:7}, policy=$POLICY, rule=$RULE, model=${MODEL:-既定}, 差分 $(wc -l <"$WORK/pr/pr.diff" | tr -d ' ') 行）"
T0=$SECONDS
MODEL_ARGS=()
[ -n "$MODEL" ] && MODEL_ARGS=(--model "$MODEL")
# 失敗しても止めずに結果を見る（--output-format json ではエラーも stdout の JSON に出る）
RC=0
(
  cd "$WORK/pr"
  "$CLAUDE" -p ${MODEL_ARGS[@]+"${MODEL_ARGS[@]}"} \
    --tools "Read,Grep,Glob" \
    --permission-mode dontAsk \
    --output-format json \
    --json-schema "$SCHEMA" \
    "$(cat "$PROMPT_FILE")" </dev/null
) >"$WORK/claude.json" || RC=$?

if [ "$RC" != 0 ] || ! jq -e '(.is_error | not) and .structured_output != null' "$WORK/claude.json" >/dev/null 2>&1; then
  log "Claude が失敗しました（exit $RC、$((SECONDS - T0)) 秒）: $(jq -r '.result // .error // empty' "$WORK/claude.json" 2>/dev/null | head -c 500 || true) $(head -c 500 "$WORK/claude.json")"
  rm -f "$VERDICT"
  record skip "Claude の結果を読めなかった"
  exit 1
fi
jq '.structured_output' "$WORK/claude.json" >"$WORK/result.json"

count() { jq --arg s "$1" '[.findings[] | select(.severity == $s)] | length' "$WORK/result.json"; }
MUST="$(count must)"
WANT="$(count want)"
NIT="$(count nit)"
TOTAL=$((MUST + WANT + NIT))

if [ "$POLICY" = comment_only ] || { [ "$POLICY" != approve_always ] && [ "$MUST" -gt 0 ]; }; then
  RECOMMEND=comment
else
  RECOMMEND=approve
fi
# まとめだけのときは、アプリのボタン（submit-review の 4 択）に合わせて
# 「指摘はあるが must は無い」を approve_comment（まとめを付けて Approve）にする
if [ "$POLICY" = report ] && [ "$RECOMMEND" = approve ] && [ "$TOTAL" -gt 0 ]; then
  RECOMMEND=approve_comment
fi
jq --arg sha "$SHA" --arg rec "$RECOMMEND" \
  --arg body "$BODY" \
  '{state: "done", reviewed_sha: $sha, must: [.findings[] | select(.severity == "must")],
    want: [.findings[] | select(.severity == "want")], nit: [.findings[] | select(.severity == "nit")],
    recommend: $rec, summary: .summary, report: $body}' \
  "$WORK/result.json" >"$WORK/verdict.json"
log "判定: must=$MUST want=$WANT nit=$NIT → $RECOMMEND（Claude $((SECONDS - T0)) 秒）"

# --- まとめコメントの本文 ----------------------------------------------------
jq -r --arg repo "$REPO" --arg sha "$SHA" -f "$SCRIPT_DIR/review-body.jq" "$WORK/result.json" >"$BODY"
mv "$WORK/verdict.json" "$VERDICT"

if [ "$POLICY" = report ]; then
  log "まとめを作りました（GitHub には書いていない）: $BODY"
  exit 0
fi

# --- GitHub に書く（レビュー 1 件だけ） ---------------------------------------
CURRENT="$(gh api "repos/$REPO/pulls/$NUMBER" --jq .head.sha)"
if [ "$CURRENT" != "$SHA" ]; then
  log "レビュー中に head が ${SHA:0:7} → ${CURRENT:0:7} に動いたので書き込まない"
  record skip "head が動いた（${CURRENT:0:7}）"
  # 状態は「自動進行中」のまま変わらずフックも走らないので、新しい head で 1 回だけやり直す。
  if [ "${AUTO_REVIEW_RETRIED:-0}" = 0 ]; then
    rm -rf "$WORK"
    rmdir "$LOCK" 2>/dev/null || true
    AUTO_REVIEW_RETRIED=1 exec "$0" "$@"
  fi
  exit 0
fi

submit() { # submit <COMMENT|APPROVE> [body-file]
  local args=(-X POST "repos/$REPO/pulls/$NUMBER/reviews" -f "event=$1" -f "commit_id=$SHA")
  [ -n "${2:-}" ] && args+=(-F "body=@$2")
  gh api "${args[@]}" --jq .html_url
}

if [ "$RECOMMEND" = approve ]; then
  if [ "$TOTAL" -gt 0 ]; then URL="$(submit APPROVE "$BODY")"; else URL="$(submit APPROVE)"; fi
  log "Approve しました: $URL"
  record approve "must=$MUST want=$WANT nit=$NIT $URL"
elif [ "$TOTAL" -gt 0 ]; then
  URL="$(submit COMMENT "$BODY")"
  log "まとめコメントを投稿しました: $URL"
  record comment "must=$MUST want=$WANT nit=$NIT $URL"
else
  log "指摘なし。comment_only なので Approve は人が決める"
  record none "指摘なし"
fi
