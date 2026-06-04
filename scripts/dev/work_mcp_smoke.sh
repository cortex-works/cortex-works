#!/usr/bin/env bash
set -euo pipefail

MCP_BIN="./target/release/cortex-mcp"
API_BASE="${CORTEX_WORK_API_BASE:-http://127.0.0.1:47474/api/work}"

if [ ! -f "$MCP_BIN" ]; then
  echo "Building cortex-mcp..."
  cargo build --release -p cortex-mcp
fi

echo "=== Work MCP Smoke Test ==="

send() {
  local msg="$1"
  echo "$msg" | "$MCP_BIN" 2>/dev/null | head -1
}

# 1. Initialize
echo "--- 1. Initialize ---"
INIT='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"smoke","version":"0.1"}}}'
RESP=$(send "$INIT")
echo "$RESP" | python3 -m json.tool 2>/dev/null || echo "$RESP"
echo "$RESP" | python3 -c "import sys,json; d=json.load(sys.stdin); assert d.get('result',{}).get('protocolVersion'), 'init failed'; print('OK: initialized')" || exit 1

# 2. List tools
echo "--- 2. tools/list ---"
LIST='{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}'
RESP=$(send "$LIST")
TOOL_NAMES=$(echo "$RESP" | python3 -c "import sys,json; d=json.load(sys.stdin); print(' '.join(t['name'] for t in d['result']['tools']))")
echo "Tools: $TOOL_NAMES"
for t in cortex_work_project cortex_work_task cortex_work_doc cortex_work_search cortex_work_comment cortex_work_link cortex_work_attachment; do
  echo "$TOOL_NAMES" | grep -qw "$t" || { echo "MISSING tool: $t"; exit 1; }
done
echo "OK: all 7 tools present"

# 3. Create project
echo "--- 3. Create project ---"
SUFFIX=$(date +%s)
CALL='{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"cortex_work_project","arguments":{"action":"create","name":"MCP Smoke '"$SUFFIX"'","key":"MCP","description":"smoke test project"}}}'
RESP=$(send "$CALL")
echo "$RESP" | python3 -c "
import sys,json
d=json.load(sys.stdin)
text=d['result']['content'][0]['text']
proj=json.loads(text) if text.startswith('{') else json.loads(text.split('\n',1)[-1] if '\n' in text else text)
assert proj.get('ok') or proj.get('item') or proj.get('id'), f'unexpected: {text[:200]}'
print('OK: project created')
" || { echo "FAIL: create project"; echo "$RESP"; exit 1; }

# Extract project_id
PROJECT_ID=$(echo "$RESP" | python3 -c "
import sys,json
d=json.load(sys.stdin)
text=d['result']['content'][0]['text']
# could be nested envelope
import re
m=re.search(r'\"id\"\s*:\s*\"([^\"]+)\"', text)
print(m.group(1) if m else '')
")
echo "Project ID: $PROJECT_ID"
[ -n "$PROJECT_ID" ] || { echo "FAIL: no project_id"; exit 1; }

# 4. Create task
echo "--- 4. Create task ---"
CALL='{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"cortex_work_task","arguments":{"action":"create","project_id":"'"$PROJECT_ID"'","title":"MCP Task '"$SUFFIX"'","description":"test task","priority":"high"}}}'
RESP=$(send "$CALL")
TASK_ID=$(echo "$RESP" | python3 -c "
import sys,json,re
d=json.load(sys.stdin)
text=d['result']['content'][0]['text']
m=re.search(r'\"id\"\s*:\s*\"([^\"]+)\"', text)
print(m.group(1) if m else '')
")
TASK_KEY=$(echo "$RESP" | python3 -c "
import sys,json,re
d=json.load(sys.stdin)
text=d['result']['content'][0]['text']
m=re.search(r'\"task_key\"\s*:\s*\"([^\"]+)\"', text)
print(m.group(1) if m else '')
")
echo "Task ID: $TASK_ID  Key: $TASK_KEY"
[ -n "$TASK_ID" ] || { echo "FAIL: create task"; echo "$RESP"; exit 1; }
echo "OK: task created"

# 5. Move task
echo "--- 5. Move task ---"
CALL='{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"cortex_work_task","arguments":{"action":"move","task_id":"'"$TASK_ID"'","status":"in_progress"}}}'
RESP=$(send "$CALL")
echo "$RESP" | python3 -c "
import sys,json
d=json.load(sys.stdin)
text=d['result']['content'][0]['text']
assert 'in_progress' in text or 'ok' in text.lower(), f'move failed: {text[:200]}'
print('OK: task moved to in_progress')
" || { echo "FAIL: move task"; echo "$RESP"; exit 1; }

# 6. Search
echo "--- 6. Search ---"
CALL='{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"cortex_work_search","arguments":{"q":"'"$SUFFIX"'"}}}'
RESP=$(send "$CALL")
echo "$RESP" | python3 -c "
import sys,json
d=json.load(sys.stdin)
text=d['result']['content'][0]['text']
assert '"$SUFFIX"' in text or 'MCP' in text, f'search empty: {text[:200]}'
print('OK: search returned results')
" || { echo "FAIL: search"; echo "$RESP"; exit 1; }

echo ""
echo "=== All MCP smoke tests passed ==="
