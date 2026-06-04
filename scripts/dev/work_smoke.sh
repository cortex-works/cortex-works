#!/usr/bin/env bash
set -euo pipefail

BASE="http://127.0.0.1:47474/api/work"
ACTOR='{"kind":"smoke","id":"smoke","source_surface":"smoke"}'
PASS=0; FAIL=0

ok() { echo "ok: $1"; PASS=$((PASS+1)); }
fail() { echo "FAIL: $1 — $2"; FAIL=$((FAIL+1)); }

check_ok() {
  local label="$1"; shift
  local body
  body=$(curl -sf "$@") || { fail "$label" "curl error"; return; }
  echo "$body" | grep -q '"ok":true' && ok "$label" || fail "$label" "$body"
}

check_404() {
  local label="$1"; shift
  local code
  code=$(curl -s -o /dev/null -w "%{http_code}" "$@")
  [ "$code" = "404" ] && ok "$label" || fail "$label" "expected 404 got $code"
}

# health
curl -sf "http://127.0.0.1:47474/api/health" >/dev/null || { echo "SKIP: daemon not running"; exit 0; }

# create project
PROJ=$(curl -sf -X POST "$BASE/projects" -H "Content-Type: application/json" \
  -d "{\"item\":{\"name\":\"SmokeProj\",\"key\":\"SMK\",\"description\":\"smoke\"},\"actor\":$ACTOR}")
echo "$PROJ" | grep -q '"ok":true' && ok "create project" || { fail "create project" "$PROJ"; exit 1; }
PROJ_ID=$(echo "$PROJ" | grep -o '"id":"[^"]*"' | head -1 | cut -d'"' -f4)

# create task
TASK=$(curl -sf -X POST "$BASE/projects/$PROJ_ID/tasks" -H "Content-Type: application/json" \
  -d "{\"item\":{\"title\":\"Smoke Task\",\"status\":\"todo\",\"priority\":\"medium\"},\"actor\":$ACTOR}")
echo "$TASK" | grep -q '"ok":true' && ok "create task" || fail "create task" "$TASK"
TASK_ID=$(echo "$TASK" | grep -o '"id":"[^"]*"' | head -1 | cut -d'"' -f4)

# move task
check_ok "move task" -X POST "$BASE/tasks/$TASK_ID/move" -H "Content-Type: application/json" \
  -d "{\"item\":{\"status\":\"in_progress\"},\"actor\":$ACTOR}"

# create/update overview
check_ok "update overview" -X PUT "$BASE/projects/$PROJ_ID/overview" -H "Content-Type: application/json" \
  -d "{\"item\":{\"body\":\"## Overview\",\"title\":\"Overview\"},\"actor\":$ACTOR}"

# create doc
DOC=$(curl -sf -X POST "$BASE/projects/$PROJ_ID/docs" -H "Content-Type: application/json" \
  -d "{\"item\":{\"title\":\"Smoke Doc\",\"body\":\"hello\",\"status\":\"draft\"},\"actor\":$ACTOR}")
echo "$DOC" | grep -q '"ok":true' && ok "create doc" || fail "create doc" "$DOC"
DOC_ID=$(echo "$DOC" | grep -o '"id":"[^"]*"' | head -1 | cut -d'"' -f4)

# task comment
check_ok "task comment" -X POST "$BASE/tasks/$TASK_ID/comments" -H "Content-Type: application/json" \
  -d "{\"item\":{\"body\":\"smoke comment\"},\"actor\":$ACTOR}"

# task link
check_ok "task link" -X POST "$BASE/tasks/$TASK_ID/links" -H "Content-Type: application/json" \
  -d "{\"item\":{\"target_type\":\"doc\",\"target_id\":\"$DOC_ID\",\"relation\":\"references\"},\"actor\":$ACTOR}"

# task attachment metadata
check_ok "task attachment" -X POST "$BASE/tasks/$TASK_ID/attachments" -H "Content-Type: application/json" \
  -d "{\"item\":{\"name\":\"file.txt\",\"content_type\":\"text/plain\",\"size_bytes\":42},\"actor\":$ACTOR}"

# POST search
check_ok "POST search" -X POST "$BASE/search" -H "Content-Type: application/json" \
  -d '{"q":"smoke"}'

# link-recent-memory (graceful skip if memory service unavailable)
MEM=$(curl -sf -X POST "$BASE/tasks/$TASK_ID/link-recent-memory" -H "Content-Type: application/json" \
  -d "{\"item\":{\"limit\":3},\"actor\":$ACTOR}" 2>/dev/null || echo '{"ok":false,"error":"unavailable"}')
echo "$MEM" | grep -q '"ok":true' && ok "link-recent-memory" \
  || echo "skip: link-recent-memory (memory service unavailable)"

# 404 for missing task
check_404 "404 missing task" "$BASE/tasks/nonexistent-task-id"

# 404 for missing doc
check_404 "404 missing doc" "$BASE/docs/nonexistent-doc-id"

echo ""
echo "smoke: pass=$PASS fail=$FAIL"
[ "$FAIL" -eq 0 ]
