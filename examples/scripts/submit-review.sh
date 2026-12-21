#!/usr/bin/env bash
# submit-review <owner/repo> <number> <approve|approve_comment|comment|skip>
#
# `auto-review <repo> <number> report` で作ったまとめを見て、人が判定した結果を送る。
# メニューバーアプリ / TUI の [[actions]] から呼ぶ想定。
#   approve          … 本文なしで Approve
#   approve_comment  … まとめコメントを本文にして Approve
#   comment          … まとめコメントを COMMENT レビューで 1 件
#   skip             … 何も送らない（見送り）。この head では「今やること」から外れる
#
# 送るのはレビュー 1 件だけで、まとめた commit（reviewed_sha）に固定する。
# まとめのあとに head が動いていたら、まとめを作り直すよう言って何もしない。
# 自分がもう Approve していたら Approve は送らない。
# 送ったものは `gh-review-watcher record-action` で記録する（policy は manual）。
#
# 依存: gh（認証済み）、jq、gh-review-watcher（PATH 上）
set -euo pipefail

REPO="$1"
NUMBER="$2"
DECISION="$3"

STATE_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/gh-review-watcher"
KEY="${REPO//\//-}-${NUMBER}"
VERDICT="$STATE_DIR/reviews/$KEY.json"
BODY="$STATE_DIR/reviews/$KEY.md"
SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"

log() { echo "[submit-review $(date '+%F %T')] $REPO#$NUMBER: $*" >&2; }
die() { log "$*"; exit 1; }

case "$DECISION" in
  approve | approve_comment | comment | skip) ;;
  *) die "知らない判定: $DECISION（approve / approve_comment / comment / skip）" ;;
esac

[ -f "$VERDICT" ] || die "まとめがありません。先に「まとめを作る」を実行してください"
jq -e '(.state // "done") == "done" or .state == "skipped"' "$VERDICT" >/dev/null ||
  die "まとめを作っている途中です"
SHA="$(jq -r '.reviewed_sha // ""' "$VERDICT")"
[ -n "$SHA" ] || die "まとめにレビューした commit が書かれていません"

CURRENT="$(gh api "repos/$REPO/pulls/$NUMBER" --jq .head.sha)"
if [ "$CURRENT" != "$SHA" ]; then
  die "まとめ（${SHA:0:7}）のあとに head が ${CURRENT:0:7} に動きました。まとめを作り直してください"
fi

record() { # record <action> [note]
  gh-review-watcher record-action "$REPO" "$NUMBER" "$1" \
    --policy manual --sha "$SHA" --note "${2:-}" ||
    log "record-action に失敗（操作自体は済んでいる）"
}

if [ "$DECISION" = skip ]; then
  tmp="$(mktemp)"
  jq '.state = "skipped"' "$VERDICT" >"$tmp" && mv "$tmp" "$VERDICT"
  log "見送りにしました（${SHA:0:7}）"
  record skip "見送り"
  exit 0
fi

# まとめコメントの本文。auto-review が書いたものが無ければ判定ファイルから作る。
if [ "$DECISION" != approve ] && [ ! -s "$BODY" ]; then
  jq '{summary: (.summary // ""), findings: ((.must // []) + (.want // []) + (.nit // []) | map(objects))}' "$VERDICT" |
    jq -r --arg repo "$REPO" --arg sha "$SHA" -f "$SCRIPT_DIR/review-body.jq" >"$BODY"
fi

if [ "$DECISION" != comment ]; then
  ME="$(gh api user --jq .login)"
  if gh api "repos/$REPO/pulls/$NUMBER/reviews?per_page=100" |
    jq -e --arg me "$ME" --arg sha "$SHA" \
      'any(.[]; .user.login == $me and .state == "APPROVED" and .commit_id == $sha)' >/dev/null; then
    die "この commit はもう Approve しています"
  fi
fi

submit() { # submit <COMMENT|APPROVE> [body-file]
  local args=(-X POST "repos/$REPO/pulls/$NUMBER/reviews" -f "event=$1" -f "commit_id=$SHA")
  [ -n "${2:-}" ] && args+=(-F "body=@$2")
  gh api "${args[@]}" --jq .html_url
}

case "$DECISION" in
  approve) URL="$(submit APPROVE)"; record approve "$URL" ;;
  approve_comment) URL="$(submit APPROVE "$BODY")"; record approve "まとめ付き $URL" ;;
  comment) URL="$(submit COMMENT "$BODY")"; record comment "$URL" ;;
esac
log "送りました: $URL"
