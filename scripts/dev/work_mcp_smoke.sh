#!/usr/bin/env bash
set -euo pipefail

MCP_BIN="./target/release/cortex-mcp"

if [ ! -f "$MCP_BIN" ]; then
  echo "Building cortex-mcp..."
  cargo build --release -p cortex-mcp
fi

echo "=== Work MCP Smoke Test ==="

send() {
  local msg="$1"
  echo "$msg" | "$MCP_BIN" 2>/dev/null | head -1
}

# Helper: call MCP tool and return the text content
call_tool() {
  local id="$1" name="$2" args="$3"
  local req="{\"jsonrpc\":\"2.0\",\"id\":$id,\"method\":\"tools/call\",\"params\":{\"name\":\"$name\",\"arguments\":$args}}"
  local resp
  resp=$(send "$req")
  local is_err
  is_err=$(echo "$resp" | python3 -c "import sys,json; d=json.load(sys.stdin); print(d.get('result',{}).get('isError',False))" 2>/dev/null || echo "True")
  if [ "$is_err" = "True" ]; then
    echo "ERROR: $resp" >&2
    return 1
  fi
  echo "$resp" | python3 -c "import sys,json; d=json.load(sys.stdin); print(d['result']['content'][0]['text'])"
}

SUFFIX=$(date +%s)

# 1. Initialize
echo "--- 1. Initialize ---"
INIT='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"smoke","version":"0.1"}}}'
RESP=$(send "$INIT")
echo "$RESP" | python3 -c "import sys,json; d=json.load(sys.stdin); assert d.get('result',{}).get('protocolVersion'), 'init failed'; print('OK: initialized')" || exit 1

# 2. List tools
echo "--- 2. tools/list ---"
LIST='{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}'
RESP=$(send "$LIST")
TOOL_NAMES=$(echo "$RESP" | python3 -c "import sys,json; d=json.load(sys.stdin); print(' '.join(t['name'] for t in d['result']['tools']))")
for t in cortex_work_project cortex_work_task cortex_work_doc cortex_work_search cortex_work_comment cortex_work_link cortex_work_attachment; do
  echo "$TOOL_NAMES" | grep -qw "$t" || { echo "MISSING tool: $t"; exit 1; }
done
echo "OK: all 7 tools present"

# 3. Create project
echo "--- 3. Create project ---"
TEXT=$(call_tool 3 cortex_work_project "{\"action\":\"create\",\"name\":\"MCP Smoke $SUFFIX\",\"key\":\"MCP\",\"description\":\"smoke test\"}")
PROJECT_ID=$(echo "$TEXT" | python3 -c "import sys,json,re; t=sys.stdin.read(); m=re.search(r'\"id\"\s*:\s*\"([^\"]+)\"',t); print(m.group(1) if m else '')")
[ -n "$PROJECT_ID" ] || { echo "FAIL: no project_id"; exit 1; }
echo "OK: project $PROJECT_ID"

# 4. Create task
echo "--- 4. Create task ---"
TEXT=$(call_tool 4 cortex_work_task "{\"action\":\"create\",\"project_id\":\"$PROJECT_ID\",\"title\":\"Task $SUFFIX\",\"description\":\"test\",\"priority\":\"high\"}")
TASK_ID=$(echo "$TEXT" | python3 -c "import sys,json,re; t=sys.stdin.read(); m=re.search(r'\"id\"\s*:\s*\"([^\"]+)\"',t); print(m.group(1) if m else '')")
TASK_KEY=$(echo "$TEXT" | python3 -c "import sys,json,re; t=sys.stdin.read(); m=re.search(r'\"task_key\"\s*:\s*\"([^\"]+)\"',t); print(m.group(1) if m else '')")
[ -n "$TASK_ID" ] || { echo "FAIL: no task_id"; exit 1; }
echo "OK: task $TASK_KEY ($TASK_ID)"

# 5. Move task
echo "--- 5. Move task ---"
TEXT=$(call_tool 5 cortex_work_task "{\"action\":\"move\",\"task_id\":\"$TASK_ID\",\"status\":\"in_progress\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert 'in_progress' in t, f'move failed: {t[:200]}'; print('OK: moved')" || exit 1

# 6. Update overview
echo "--- 6. Update overview ---"
TEXT=$(call_tool 6 cortex_work_doc "{\"action\":\"update_overview\",\"project_id\":\"$PROJECT_ID\",\"body\":\"# Smoke Test\\nRun at $SUFFIX\",\"title\":\"Overview\",\"path\":\"/Overview.md\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert 'Overview' in t or 'overview' in t.lower() or 'ok' in t.lower() or '{' in t, f'overview failed: {t[:200]}'; print('OK: overview updated')" || exit 1

# 7. Create doc
echo "--- 7. Create doc ---"
TEXT=$(call_tool 7 cortex_work_doc "{\"action\":\"create\",\"project_id\":\"$PROJECT_ID\",\"title\":\"Doc $SUFFIX\",\"body\":\"doc body text\",\"doc_type\":\"note\"}")
DOC_ID=$(echo "$TEXT" | python3 -c "import sys,json,re; t=sys.stdin.read(); m=re.search(r'\"id\"\s*:\s*\"([^\"]+)\"',t); print(m.group(1) if m else '')")
[ -n "$DOC_ID" ] || { echo "FAIL: no doc_id"; exit 1; }
echo "OK: doc $DOC_ID"

# 8. Search (POST)
echo "--- 8. Search ---"
TEXT=$(call_tool 8 cortex_work_search "{\"q\":\"$SUFFIX\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert '$SUFFIX' in t or 'MCP' in t, f'search empty: {t[:200]}'; print('OK: search found results')" || exit 1

# 9. Task comment create
echo "--- 9. Task comment ---"
TEXT=$(call_tool 9 cortex_work_comment "{\"action\":\"create\",\"project_id\":\"$PROJECT_ID\",\"entity_type\":\"task\",\"entity_id\":\"$TASK_ID\",\"body\":\"task comment $SUFFIX\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert 'task comment' in t or '{' in t, f'comment failed: {t[:200]}'; print('OK: task comment created')" || exit 1

# 10. Task comment list
echo "--- 10. Task comment list ---"
TEXT=$(call_tool 10 cortex_work_comment "{\"action\":\"list\",\"project_id\":\"$PROJECT_ID\",\"entity_type\":\"task\",\"entity_id\":\"$TASK_ID\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert 'task comment $SUFFIX' in t, f'comment list missing: {t[:200]}'; print('OK: task comment listed')" || exit 1

# 11. Doc comment create
echo "--- 11. Doc comment ---"
TEXT=$(call_tool 11 cortex_work_comment "{\"action\":\"create\",\"project_id\":\"$PROJECT_ID\",\"entity_type\":\"doc\",\"entity_id\":\"$DOC_ID\",\"body\":\"doc comment $SUFFIX\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert 'doc comment' in t or '{' in t, f'doc comment failed: {t[:200]}'; print('OK: doc comment created')" || exit 1

# 12. Doc comment list
echo "--- 12. Doc comment list ---"
TEXT=$(call_tool 12 cortex_work_comment "{\"action\":\"list\",\"project_id\":\"$PROJECT_ID\",\"entity_type\":\"doc\",\"entity_id\":\"$DOC_ID\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert 'doc comment $SUFFIX' in t, f'doc comment list missing: {t[:200]}'; print('OK: doc comment listed')" || exit 1

# 13. Task link create
echo "--- 13. Task link ---"
TEXT=$(call_tool 13 cortex_work_link "{\"action\":\"create\",\"project_id\":\"$PROJECT_ID\",\"task_id\":\"$TASK_ID\",\"target_uri\":\"https://example.com/$SUFFIX\",\"relation\":\"reference\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert 'example.com' in t or '{' in t, f'link failed: {t[:200]}'; print('OK: task link created')" || exit 1

# 14. Task link list
echo "--- 14. Task link list ---"
TEXT=$(call_tool 14 cortex_work_link "{\"action\":\"list\",\"project_id\":\"$PROJECT_ID\",\"task_id\":\"$TASK_ID\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert 'example.com' in t, f'link list missing: {t[:200]}'; print('OK: task link listed')" || exit 1

# 15. Task attachment create
echo "--- 15. Task attachment ---"
TEXT=$(call_tool 15 cortex_work_attachment "{\"action\":\"create\",\"project_id\":\"$PROJECT_ID\",\"task_id\":\"$TASK_ID\",\"name\":\"file-$SUFFIX.txt\",\"content_type\":\"text/plain\",\"storage_uri\":\"/tmp/file-$SUFFIX.txt\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert 'file' in t or '{' in t, f'attachment failed: {t[:200]}'; print('OK: task attachment created')" || exit 1

# 16. Task attachment list
echo "--- 16. Task attachment list ---"
TEXT=$(call_tool 16 cortex_work_attachment "{\"action\":\"list\",\"project_id\":\"$PROJECT_ID\",\"task_id\":\"$TASK_ID\"}")
echo "$TEXT" | python3 -c "import sys; t=sys.stdin.read(); assert 'file-$SUFFIX' in t, f'attachment list missing: {t[:200]}'; print('OK: task attachment listed')" || exit 1

echo ""
echo "=== All 16 MCP smoke tests passed ==="
