#!/usr/bin/env bash
# auto-merge <owner/repo> <number> <on|off> [head_sha]
#
# GitHub のオートマージ（必要なチェックと承認がそろったら GitHub がマージする）を
# ON / OFF にする。メニューバーアプリ / TUI の [[actions]] から呼ぶ想定。
#   on   … `gh pr merge --auto`。head_sha を渡すと、その commit のときだけ ON にする
#          （押したあとに push されていたら何もしない）。
#          gh の仕様で、もう条件がそろっている PR はその場でマージされることがある。
#   off  … `gh pr merge --disable-auto`
#
# マージ方法は AUTO_MERGE_METHOD（squash / merge / rebase）で決める。無ければ
# リポジトリで許可されているものから squash → merge → rebase の順に選ぶ。
# リポジトリ側で「Allow auto-merge」が OFF だと GitHub が断るので、そう書いて終わる。
# やったことは `gh-review-watcher record-action` で記録する（policy は manual）。
#
# 依存: gh（認証済み）、jq、gh-review-watcher（PATH 上）
set -euo pipefail

REPO="$1"
NUMBER="$2"
MODE="$3"
SHA="${4:-}"

log() { echo "[auto-merge $(date '+%F %T')] $REPO#$NUMBER: $*" >&2; }
die() { log "$*"; exit 1; }

record() { # record <action> [note]
  gh-review-watcher record-action "$REPO" "$NUMBER" "$1" \
    --policy manual --sha "$SHA" --note "${2:-}" ||
    log "record-action に失敗（操作自体は済んでいる）"
}

case "$MODE" in
  on | off) ;;
  *) die "知らない指定: $MODE（on / off）" ;;
esac

if [ "$MODE" = off ]; then
  gh pr merge "$NUMBER" -R "$REPO" --disable-auto
  log "オートマージを OFF にしました"
  record auto_merge_off
  exit 0
fi

# 許可されていない設定は、権限があれば repos API に false で出る（無ければ null）
SETTINGS="$(gh api "repos/$REPO" \
  --jq '{auto: .allow_auto_merge, squash: .allow_squash_merge, merge: .allow_merge_commit, rebase: .allow_rebase_merge}')"
if [ "$(jq -r '.auto' <<<"$SETTINGS")" = false ]; then
  die "このリポジトリは「Allow auto-merge」が OFF なので ON にできません（Settings → General）"
fi

METHOD="${AUTO_MERGE_METHOD:-}"
if [ -z "$METHOD" ]; then
  for m in squash merge rebase; do
    if [ "$(jq -r --arg m "$m" '.[$m]' <<<"$SETTINGS")" != false ]; then
      METHOD="$m"
      break
    fi
  done
fi
case "$METHOD" in
  squash | merge | rebase) ;;
  *) die "マージ方法が決まりません（AUTO_MERGE_METHOD=${METHOD:-なし}）" ;;
esac

ARGS=(--auto "--$METHOD")
if [ -n "$SHA" ]; then
  ARGS+=(--match-head-commit "$SHA")
fi
gh pr merge "$NUMBER" -R "$REPO" "${ARGS[@]}"
log "オートマージを ON にしました（$METHOD${SHA:+, ${SHA:0:7}}）"
record auto_merge_on "$METHOD"
