#!/usr/bin/env bash
# auto-review <owner/repo> <number> <policy> [rule]
#
# rules.toml の方針（policy）に沿って、PR を自動でレビューして進める。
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
# 依存: gh（認証済み）、jq、claude（Claude Code）、gh-review-watcher（PATH 上）
set -euo pipefail

REPO="$1"
NUMBER="$2"
POLICY="$3"
RULE="${4:-}"

CLAUDE="${CLAUDE:-claude}"
STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/gh-review-watcher"
REVIEWS_DIR="$STATE_DIR/reviews"
KEY="${REPO//\//-}-${NUMBER}"
VERDICT="$REVIEWS_DIR/$KEY.json"
LOCK="$REVIEWS_DIR/.$KEY.lock"
SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
PROMPT_FILE="${AUTO_REVIEW_PROMPT:-$SCRIPT_DIR/auto-review-prompt.md}"

log() { echo "[auto-review $(date '+%F %T')] $REPO#$NUMBER: $*" >&2; }

case "$POLICY" in
  comment_only | comment_then_approve | approve_always) ;;
  ask | "") log "policy=$POLICY: 何もしない"; exit 0 ;;
  *) log "知らない policy: $POLICY"; exit 2 ;;
esac

mkdir -p "$REVIEWS_DIR"
if ! mkdir "$LOCK" 2>/dev/null; then
  log "別のレビューが実行中なのでやめる（$LOCK）"
  exit 0
fi
WORK="$(mktemp -d)"
mkdir "$WORK/pr" # Claude の作業ディレクトリ。材料だけを置く
trap 'rm -rf "$WORK"; rmdir "$LOCK" 2>/dev/null || true' EXIT

SHA="$(gh api "repos/$REPO/pulls/$NUMBER" --jq .head.sha)"

record() { # record <action> [note]
  gh-review-watcher record-action "$REPO" "$NUMBER" "$1" \
    --policy "$POLICY" --rule "$RULE" --sha "$SHA" --note "${2:-}" ||
    log "record-action に失敗（操作自体は済んでいる）"
}

if [ -f "$VERDICT" ] &&
  jq -e --arg sha "$SHA" '(.state // "done") == "done" and .reviewed_sha == $sha' "$VERDICT" >/dev/null 2>&1; then
  log "この head（${SHA:0:7}）はレビュー済みなのでやめる"
  exit 0
fi

jq -n --arg sha "$SHA" '{state: "reviewing", reviewed_sha: $sha}' >"$VERDICT"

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

log "Claude でレビュー開始（${SHA:0:7}, policy=$POLICY, rule=$RULE）"
(
  cd "$WORK/pr"
  "$CLAUDE" -p \
    --tools "Read,Grep,Glob" \
    --permission-mode dontAsk \
    --output-format json \
    --json-schema "$SCHEMA" \
    "$(cat "$PROMPT_FILE")" </dev/null
) >"$WORK/claude.json"

if ! jq -e '(.is_error | not) and .structured_output != null' "$WORK/claude.json" >/dev/null; then
  log "Claude の結果を読めなかった: $(head -c 500 "$WORK/claude.json")"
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

if [ "$POLICY" = comment_only ] || { [ "$POLICY" = comment_then_approve ] && [ "$MUST" -gt 0 ]; }; then
  RECOMMEND=comment
else
  RECOMMEND=approve
fi
jq --arg sha "$SHA" --arg rec "$RECOMMEND" \
  '{state: "done", reviewed_sha: $sha, must: [.findings[] | select(.severity == "must")],
    want: [.findings[] | select(.severity == "want")], nit: [.findings[] | select(.severity == "nit")],
    recommend: $rec, report: .summary}' \
  "$WORK/result.json" >"$VERDICT"
log "判定: must=$MUST want=$WANT nit=$NIT → $RECOMMEND"

# --- まとめコメントの本文 ----------------------------------------------------
if [ "$MUST" -gt 0 ]; then ALERT=CAUTION; elif [ "$WANT" -gt 0 ]; then ALERT=WARNING; else ALERT=NOTE; fi
jq -r --arg repo "$REPO" --arg sha "$SHA" --arg alert "$ALERT" '
  def badge: {"must": "![must](https://img.shields.io/badge/review-must-red.svg)",
              "want": "![want](https://img.shields.io/badge/review-want-orange.svg)",
              "nit":  "![nit](https://img.shields.io/badge/review-nit-lightgrey.svg)"}[.];
  def order: {"must": 0, "want": 1, "nit": 2}[.severity];
  def lines: "#L\(.line_start)" + (if (.line_end // .line_start) > .line_start then "-L\(.line_end)" else "" end);
  "> [!\($alert)]\n> \(.summary)\n",
  ([.findings[]] | sort_by(order) | to_entries[] |
    "### \(.key + 1). \(.value.severity | badge) \(.value.title)\n" +
    "https://github.com/\($repo)/blob/\($sha)/\(.value.path)\(.value | lines)\n" +
    "- **問題**: \(.value.problem)\n- **影響**: \(.value.impact)\n- **提案**: \(.value.suggestion)\n"),
  "---\n_Generated by [Claude Code](https://claude.ai/code)_"
' "$WORK/result.json" >"$WORK/body.md"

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
  if [ "$TOTAL" -gt 0 ]; then URL="$(submit APPROVE "$WORK/body.md")"; else URL="$(submit APPROVE)"; fi
  log "Approve しました: $URL"
  record approve "must=$MUST want=$WANT nit=$NIT $URL"
elif [ "$TOTAL" -gt 0 ]; then
  URL="$(submit COMMENT "$WORK/body.md")"
  log "まとめコメントを投稿しました: $URL"
  record comment "must=$MUST want=$WANT nit=$NIT $URL"
else
  log "指摘なし。comment_only なので Approve は人が決める"
  record none "指摘なし"
fi
