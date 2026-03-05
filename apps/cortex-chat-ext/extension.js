const vscode = require('vscode');
const http = require('http');
const https = require('https');

// ─────────────────────────────────────────────────────────────────────────────
// CORTEX CHAT EXTENSION — UI-level compression + Copilot injection
//
// Flow: User presses Alt+Shift+C  →  showInputBox  →  local GGUF LLM compresses
//       to Robot Language  →  injected into Copilot chat panel + auto-submitted
//
// The Cloud LLM (Copilot / Anthropic) NEVER sees raw Thai or verbose English.
// ─────────────────────────────────────────────────────────────────────────────

const PORT_RANGE = [8080, 8081, 8082, 8083, 8084, 8085, 8086, 8087, 8088, 8089];

// Minimal system role — real instruction is post-prompted at end of user message
// (DeltaNet/Linear Attention has recency bias: instructions at bottom get more attention)
const COMPRESS_SYSTEM =
    'You are a strict technical text compressor. Follow the INSTRUCTION at the end of the message exactly. Never use list formatting.';

// Build post-prompted user message: [TEXT]...[\/TEXT] then instruction last
function buildCompressPrompt(text) {
    return (
        '[TEXT]\n' + text + '\n[/TEXT]\n\n' +
        'INSTRUCTION: Extract ONLY explicit actionable technical commands from the text above. ' +
        '100% English. Max 15 words. ' +
        'Output MUST be a SINGLE LINE. NO lists, NO bullet points, NO numbers (no "1." "2."). ' +
        'Telegraphic shorthand only. Separate actions with periods. ' +
        'DO NOT invent or extrapolate actions. Ignore reasons and apologies.'
    );
}

function normalizeCompressedOutput(text, sourceText = '') {
    const oneLine = (text || '')
        .replace(/\r?\n+/g, ' ')
        .replace(/\s+/g, ' ')
        .trim();

    // Remove common ordered/bullet-list prefixes that waste tokens.
    const noLists = oneLine
        .replace(/(?:^|\s)\d+\.\s+/g, ' ')
        .replace(/(?:^|\s)[\-*•]\s+/g, ' ')
        .replace(/\s+/g, ' ')
        .trim();

    const source = (sourceText || '').toLowerCase();
    const sourceTokens = new Set((source.match(/--?[a-z0-9._-]+|[a-z][a-z0-9._-]{2,}/g) || []));

    // Keep only clauses that reference explicit technical anchors from the source text.
    // Split on sentence boundaries but do not break decimal values like 0.0 or 1.15.
    const clauses = noLists
        .split(/\s*(?:(?<!\d)\.(?!\d)|;)+\s*/)
        .map(s => s.trim())
        .filter(Boolean);

    const filtered = clauses.filter(clause => {
        const c = clause.toLowerCase();
        const tokens = c.match(/--?[a-z0-9._-]+|[a-z][a-z0-9._-]{2,}/g) || [];
        return tokens.some(t => sourceTokens.has(t));
    });

    const compact = (filtered.length ? filtered : clauses)
        .join('. ')
        .replace(/\s+/g, ' ')
        .replace(/\.{2,}/g, '.')
        .trim();

    // Remove common extrapolation artifacts that frequently appear as false actions.
    const sanitized = compact
        .replace(/\bset\s+kv\s*cache\s*size\b/ig, '')
        .replace(/\blimit\s+attention\s+scope\b/ig, '')
        .replace(/\benable\s+deltanet\s+for\s+compression\b/ig, '')
        .replace(/\bmaximize\s+context\s+window\b/ig, '')
        .replace(/\s+/g, ' ')
        .trim();

    // Keep output compact and stable for token golfing.
    return sanitized.split(' ').slice(0, 15).join(' ').trim();
}

// ── Known HuggingFace model presets ─────────────────────────────────────────
// `id` uses llama.cpp / HF style: "org/repo:quant"
const KNOWN_MODELS = [
    { label: 'Qwen3-1.7B  Q4_K_M  (1.1 GB) ★ default', id: 'unsloth/Qwen3-1.7B-GGUF:Q4_K_M' },
    { label: 'Qwen3-1.7B  Q8_0   (1.9 GB)',             id: 'unsloth/Qwen3-1.7B-GGUF:Q8_0'   },
    { label: 'Qwen3-4B    Q4_K_M  (2.6 GB)',            id: 'unsloth/Qwen3-4B-GGUF:Q4_K_M'   },
    { label: 'Qwen3-4B    Q8_0   (4.7 GB)',             id: 'unsloth/Qwen3-4B-GGUF:Q8_0'     },
    { label: 'Qwen3-8B    Q4_K_M  (5.2 GB)',            id: 'unsloth/Qwen3-8B-GGUF:Q4_K_M'   },
    { label: 'Qwen3-14B   Q4_K_M  (9.8 GB)',            id: 'unsloth/Qwen3-14B-GGUF:Q4_K_M'  },
];

// ── Parse a model ID string ────────────────────────────────────────────────
// Returns { repo, file, quant }.
//   quant is non-null when the file must be resolved via HF API.
//
// Accepted formats:
//   org/repo:quant          → { repo:'org/repo', file:null,      quant:'Q4_K_M' }
//   org/repo/file.gguf      → { repo:'org/repo', file:'f.gguf',  quant:null }
//   https://hf.co/.../f.gguf → { repo:'org/repo', file:'f.gguf',  quant:null }
//   file.gguf               → { repo:'',         file:'f.gguf',  quant:null }
function parseModelId(input) {
    const s = (input || '').trim();
    // Full HF URL
    const urlMatch = s.match(/huggingface\.co\/([^/]+\/[^/]+)\/resolve\/[^/]+\/([^/?#]+\.gguf)/i);
    if (urlMatch) return { repo: urlMatch[1], file: urlMatch[2], quant: null };
    // org/repo:quant  (llama.cpp / HF style)
    const colonMatch = s.match(/^([^/]+\/[^/:]+):([^/\s]+)$/);
    if (colonMatch) return { repo: colonMatch[1], file: null, quant: colonMatch[2] };
    // org/repo/file.gguf
    if (s.includes('/') && s.endsWith('.gguf')) {
        const slash = s.lastIndexOf('/');
        return { repo: s.slice(0, slash), file: s.slice(slash + 1), quant: null };
    }
    // bare filename
    return { repo: '', file: s, quant: null };
}

// ── Resolve org/repo:quant → actual filename via HF siblings API ─────────────
function resolveHFQuant(repo, quant) {
    return new Promise(resolve => {
        const req = https.get(
            `https://huggingface.co/api/models/${encodeURIComponent(repo).replace('%2F', '/')}`,
            { headers: { 'User-Agent': 'cortex-chat-vscode/1.0' } },
            res => {
                let data = '';
                res.on('data', d => data += d);
                res.on('end', () => {
                    try {
                        const files = (JSON.parse(data).siblings || [])
                            .map(s => s.rfilename)
                            .filter(f => f.endsWith('.gguf'));
                        resolve(files.find(f => f.toUpperCase().includes(quant.toUpperCase())) || null);
                    } catch (_) { resolve(null); }
                });
            }
        );
        req.on('error', () => resolve(null));
        req.setTimeout(8000, () => { req.destroy(); resolve(null); });
    });
}

// ── Fully resolve a modelId to { repo, file } (async) ─────────────────────
async function resolveModelId(input) {
    const { repo, file, quant } = parseModelId(input);
    if (file) return { repo, file };  // already fully resolved
    // Need to look up the filename via HF API
    const resolved = await resolveHFQuant(repo, quant);
    if (resolved) return { repo, file: resolved };
    throw new Error(`Cannot resolve "${quant}" in ${repo} — check the repo name or use the full filename`);
}

// ── List models (GET /v1/local/models) ───────────────────────────────────────
function listModels(port) {
    return new Promise((resolve) => {
        const req = http.request({
            hostname: '127.0.0.1', port, path: '/v1/local/models', method: 'GET'
        }, res => {
            let data = '';
            res.on('data', d => data += d);
            res.on('end', () => {
                try { resolve(JSON.parse(data).models || []); }
                catch (_) { resolve([]); }
            });
        });
        req.on('error', () => resolve([]));
        req.setTimeout(3000, () => { req.destroy(); resolve([]); });
        req.end();
    });
}

// ── Reload model (POST /v1/local/reload-model) ────────────────────────────────
// `modelRepo` is the HuggingFace repo (e.g. "unsloth/Qwen3-4B-GGUF").
// If omitted/empty the server uses its built-in default download URL.
function reloadModel(port, modelName, modelRepo) {
    return new Promise((resolve, reject) => {
        const body = JSON.stringify({ model: modelName, repo: modelRepo || '' });
        const req = http.request({
            hostname: '127.0.0.1', port, path: '/v1/local/reload-model', method: 'POST',
            headers: { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body) }
        }, res => {
            let data = '';
            res.on('data', d => data += d);
            res.on('end', () => {
                try {
                    const json = JSON.parse(data);
                    if (res.statusCode === 200) resolve(json);
                    else reject(new Error(json.error || `status ${res.statusCode}`));
                } catch (e) { reject(e); }
            });
        });
        req.on('error', reject);
        // No timeout — download can take several minutes
        req.write(body);
        req.end();
    });
}

// ── Port probe ────────────────────────────────────────────────────────────────
function probePort(port) {
    return new Promise(resolve => {
        const req = http.request(
            { hostname: '127.0.0.1', port, path: '/v1/local/chat/completions', method: 'HEAD' },
            () => resolve(port)
        );
        req.on('error', () => resolve(null));
        req.setTimeout(300, () => { req.destroy(); resolve(null); });
        req.end();
    });
}

async function findLocalPort() {
    for (const port of PORT_RANGE) {
        const found = await probePort(port);
        if (found) return found;
    }
    return null;
}

// ── Local LLM call ────────────────────────────────────────────────────────────
function callLocalLLM(port, userPrompt) {
    return new Promise((resolve, reject) => {
        const cfg = vscode.workspace.getConfiguration('cortexChat');
        const body = JSON.stringify({
            messages: [
                { role: 'system', content: COMPRESS_SYSTEM },
                { role: 'user', content: buildCompressPrompt(userPrompt) }
            ],
            max_tokens: cfg.get('maxTokens', 60),
            temperature: cfg.get('temperature', 0.0),
            top_k: 1,
            repetition_penalty: cfg.get('repetitionPenalty', 1.15)
        });

        const req = http.request({
            hostname: '127.0.0.1',
            port,
            path: '/v1/local/chat/completions',
            method: 'POST',
            headers: {
                'Content-Type': 'application/json',
                'Content-Length': Buffer.byteLength(body)
            }
        }, res => {
            let data = '';
            res.on('data', d => data += d);
            res.on('end', () => {
                try {
                    const json = JSON.parse(data);
                    if (json.error) {
                        reject(new Error(json.error.message || 'engine_error'));
                    } else {
                        resolve(normalizeCompressedOutput(json.choices[0].message.content, userPrompt));
                    }
                } catch (e) {
                    reject(new Error('Parse error: ' + data.substring(0, 100)));
                }
            });
        });

        req.on('error', reject);
        const timeoutMs = vscode.workspace.getConfiguration('cortexChat').get('llmTimeoutMs', 30000);
        req.setTimeout(timeoutMs, () => { req.destroy(); reject(new Error(`Timeout after ${timeoutMs}ms`)); });
        req.write(body);
        req.end();
    });
}

// ── Health check (fast ping — 1.5s timeout) ───────────────────────────────────
function checkHealth(port) {
    return new Promise(resolve => {
        const body = JSON.stringify({
            messages: [{ role: 'user', content: 'ping' }],
            max_tokens: 1,
            temperature: 0.0
        });
        const req = http.request({
            hostname: '127.0.0.1', port,
            path: '/v1/local/chat/completions', method: 'POST',
            headers: { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body) }
        }, res => { res.resume(); resolve(res.statusCode < 500); });
        req.on('error', () => resolve(false));
        req.setTimeout(1500, () => { req.destroy(); resolve(false); });
        req.write(body);
        req.end();
    });
}

// ── Chunk long text by paragraphs/lines (charLimit per chunk) ─────────────────
function splitIntoChunks(text, charLimit = 300) {
    if (text.length <= charLimit) return [text];
    const chunks = [];
    let current = '';
    const paragraphs = text.split(/\n\n+/);
    for (const para of paragraphs) {
        const lines = para.split('\n');
        for (const line of lines) {
            const candidate = current ? current + '\n' + line : line;
            if (candidate.length > charLimit && current.length > 0) {
                chunks.push(current.trim());
                current = line;
            } else {
                current = candidate;
            }
        }
        current += '\n';
    }
    if (current.trim()) chunks.push(current.trim());
    return chunks.filter(c => c.length > 0);
}

// ── Sidebar WebView Provider ──────────────────────────────────────────────────
class CortexChatViewProvider {
    constructor(context) {
        this._context = context;
        this._view = null;
    }

    resolveWebviewView(webviewView) {
        this._view = webviewView;
        webviewView.webview.options = { enableScripts: true };
        webviewView.webview.html = this._html();
        webviewView.webview.onDidReceiveMessage(async msg => {
            if (msg.type === 'send') await this._handleSend(msg.text);
            if (msg.type === 'openSettings') vscode.commands.executeCommand('workbench.action.openSettings', 'cortexChat');
            if (msg.type === 'selectModel') vscode.commands.executeCommand('cortex.selectModel');
        });
    }

    async _handleSend(rawInput) {
        if (!rawInput?.trim()) return;
        const input = rawInput.trim();
        this._post({ type: 'status', text: 'checking...' });

        let payload = input;
        // skip compression for short ASCII (already minimal English)
        const skipLen = vscode.workspace.getConfiguration('cortexChat').get('skipCompressionLength', 40);
        const isAsciiShort = /^[\x00-\x7F]+$/.test(input) && input.length < skipLen;

        if (!isAsciiShort) {
            const port = await findLocalPort();
            const alive = port ? await checkHealth(port) : false;

            if (!alive) {
                // Fallback: proxy offline or unhealthy → send original prompt as-is
                this._post({ type: 'warn', text: 'proxy offline — sending raw' });
            } else {
                try {
                    const chunkSize = vscode.workspace.getConfiguration('cortexChat').get('chunkSize', 300);
                    const chunks = splitIntoChunks(input, chunkSize);
                    if (chunks.length === 1) {
                        this._post({ type: 'status', text: 'compressing...' });
                        payload = await callLocalLLM(port, input);
                    } else {
                        // Long prompt — compress each chunk then merge
                        const results = [];
                        for (let i = 0; i < chunks.length; i++) {
                            this._post({ type: 'status', text: `compressing ${i + 1}/${chunks.length}...` });
                            results.push(await callLocalLLM(port, chunks[i]));
                        }
                        const merged = results.join(' ');
                        // Recursive pass: if merged result is still long, compress once more
                        if (merged.length > chunkSize) {
                            this._post({ type: 'status', text: 'final pass...' });
                            payload = await callLocalLLM(port, merged);
                        } else {
                            payload = merged;
                        }
                    }
                } catch (e) {
                    this._post({ type: 'warn', text: `compress failed: ${e.message}` });
                    payload = input; // fallback to raw on any error
                }
            }
        }

        this._post({ type: 'sent', compressed: payload });

        try {
            await vscode.commands.executeCommand('workbench.action.chat.open', { query: payload });
            setTimeout(async () => {
                try {
                    await vscode.commands.executeCommand('workbench.action.chat.acceptInput');
                } catch (_) {
                    await vscode.env.clipboard.writeText(payload);
                    this._post({ type: 'info', text: 'copied to clipboard — paste into Copilot' });
                }
            }, 450);
        } catch (_) {
            await vscode.env.clipboard.writeText(payload);
            this._post({ type: 'info', text: 'copied to clipboard — paste into Copilot' });
        }
    }

    // Post model-loading status into the webview panel
    postModelStatus(text, isLoading = false) {
        this._post({ type: 'modelStatus', text, isLoading });
    }

    async loadModel(modelId) {
        const port = await findLocalPort();
        if (!port) {
            this.postModelStatus('⚠ proxy offline', false);
            vscode.window.showWarningMessage('Cortex proxy is offline. Start cortex-mcp first.');
            return;
        }
        // Show the human-readable id immediately while we (possibly) resolve quant
        this.postModelStatus(`🔄 resolving ${modelId}…`, true);
        vscode.window.setStatusBarMessage(`$(sync~spin) Cortex: resolving ${modelId}…`);
        let resolved;
        try {
            resolved = await resolveModelId(modelId);
        } catch (e) {
            this.postModelStatus(`⚠ ${e.message}`, false);
            vscode.window.showErrorMessage(`Cortex: ${e.message}`);
            return;
        }
        const { file, repo } = resolved;
        const label = modelId; // keep the short form (e.g. org/repo:quant) for display
        this.postModelStatus(`🔄 loading ${label}…`, true);
        vscode.window.setStatusBarMessage(`$(sync~spin) Cortex: loading ${file}…`);
        try {
            await reloadModel(port, file, repo);
            this.postModelStatus(`✓ ${label}`, false);
            vscode.window.setStatusBarMessage(`$(zap) Cortex: ${label}`, 5000);
            vscode.window.showInformationMessage(`Cortex: model switched to ${label} (${file})`);
        } catch (e) {
            this.postModelStatus(`⚠ load failed: ${e.message}`, false);
            vscode.window.showErrorMessage(`Cortex: model load failed — ${e.message}`);
        }
    }

    _post(msg) { if (this._view) this._view.webview.postMessage(msg); }
    focus() { if (this._view) this._view.show(true); }

    _html() {
        return /* html */`<!DOCTYPE html><html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline';">
<style>
*{box-sizing:border-box;margin:0;padding:0}
body{display:flex;flex-direction:column;height:100vh;padding:8px;gap:6px;
  font-family:var(--vscode-font-family);font-size:var(--vscode-font-size);
  color:var(--vscode-foreground);background:transparent}
#history{flex:1;overflow-y:auto;display:flex;flex-direction:column;gap:5px;padding-bottom:4px}
.msg{padding:5px 8px;border-radius:4px;font-size:12px;line-height:1.5;word-break:break-word}
.you{background:var(--vscode-input-background);border-left:2px solid var(--vscode-focusBorder,#007acc)}
.sent{background:var(--vscode-editor-selectionBackground);border-left:2px solid #e8a000;
  font-family:var(--vscode-editor-font-family,monospace);font-size:11px}
.info,.warn{font-size:11px;color:var(--vscode-descriptionForeground);font-style:italic;padding:2px 4px}
.warn{color:#e8a000}
.lbl{font-size:9px;opacity:.45;text-transform:uppercase;letter-spacing:.5px;margin-bottom:2px}
#footer{display:flex;flex-direction:column;gap:4px;flex-shrink:0}
#status{font-size:11px;color:var(--vscode-descriptionForeground);min-height:15px}
textarea{width:100%;resize:none;
  background:var(--vscode-input-background);color:var(--vscode-input-foreground);
  border:1px solid var(--vscode-input-border,transparent);border-radius:4px;
  padding:6px;font-family:var(--vscode-font-family);font-size:var(--vscode-font-size);
  outline:none;line-height:1.4}
textarea:focus{border-color:var(--vscode-focusBorder,#007acc)}
button{background:var(--vscode-button-background);color:var(--vscode-button-foreground);
  border:none;border-radius:4px;padding:6px 10px;cursor:pointer;font-size:12px;font-weight:600;width:100%}
button:hover{background:var(--vscode-button-hoverBackground)}
button:disabled{opacity:.45;cursor:default}
#gear{background:none;border:none;width:auto;padding:2px 6px;font-size:14px;opacity:.5;cursor:pointer;float:right;margin-top:-2px}
#gear:hover{opacity:1;background:none}
#model-bar{display:flex;align-items:center;gap:4px;font-size:10px;opacity:.65;padding:1px 0 3px 0;border-bottom:1px solid var(--vscode-input-border,transparent);margin-bottom:3px;min-height:16px}
#model-name{flex:1;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
#model-btn{background:none;border:none;width:auto;padding:0 4px;font-size:10px;opacity:.7;cursor:pointer;}
#model-btn:hover{opacity:1;background:none}
#loading-overlay{display:none;position:absolute;inset:0;background:rgba(0,0,0,.55);z-index:99;
  align-items:center;justify-content:center;flex-direction:column;gap:8px;border-radius:4px}
#loading-overlay.active{display:flex}
#loading-text{color:#fff;font-size:12px;text-align:center}
@keyframes spin{to{transform:rotate(360deg)}}
#spinner{width:28px;height:28px;border:3px solid rgba(255,255,255,.2);border-top-color:#fff;
  border-radius:50%;animation:spin .8s linear infinite}
body{position:relative}
.hint{font-size:10px;color:var(--vscode-descriptionForeground);text-align:center;opacity:.6}
</style>
</head><body>
<div id="loading-overlay"><div id="spinner"></div><div id="loading-text">Loading model…</div></div>
<div id="model-bar">
  <span>🧠</span>
  <span id="model-name">checking…</span>
  <button id="model-btn" title="Change model">🔄 switch</button>
</div>
<div id="history"><div class="info">⚡ พิมพ์ภาษาไทย — จะถูกบีบอัดก่อนส่ง Copilot อัตโนมัติ</div></div>
<div id="footer">
  <div style="display:flex;align-items:center;justify-content:space-between">
    <div id="status"></div>
    <button id="gear" title="Cortex Chat Settings">⚙</button>
  </div>
  <textarea id="inp" rows="3" placeholder="ช่วยแก้บักใน login.rs หน่อย&#10;หรือ / fix bug login.rs"></textarea>
  <button id="btn">⚡ Send to Copilot</button>
  <div class="hint">Ctrl+Enter / ⌘+Enter to send</div>
</div>
<script>
const api=acquireVsCodeApi(),inp=document.getElementById('inp'),btn=document.getElementById('btn'),
  hist=document.getElementById('history'),st=document.getElementById('status'),
  overlay=document.getElementById('loading-overlay'),loadTxt=document.getElementById('loading-text'),
  modelName=document.getElementById('model-name');
document.getElementById('gear').addEventListener('click',()=>api.postMessage({type:'openSettings'}));
document.getElementById('model-btn').addEventListener('click',()=>api.postMessage({type:'selectModel'}));
function esc(s){return s.replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;')}
function add(cls,lbl,txt){
  const d=document.createElement('div');d.className='msg '+cls;
  d.innerHTML='<div class="lbl">'+lbl+'</div>'+esc(txt);
  hist.appendChild(d);hist.scrollTop=hist.scrollHeight;
}
function send(){
  const t=inp.value.trim();if(!t)return;
  add('you','you',t);inp.value='';st.textContent='⏳ compressing...';btn.disabled=true;
  api.postMessage({type:'send',text:t});
}
btn.addEventListener('click',send);
inp.addEventListener('keydown',e=>{if((e.ctrlKey||e.metaKey)&&e.key==='Enter'){e.preventDefault();send();}});
window.addEventListener('message',e=>{
  const m=e.data;
  if(m.type==='status')st.textContent=m.text;
  else if(m.type==='sent'){st.textContent='✓ sent';btn.disabled=false;add('sent','→ copilot',m.compressed);}
  else if(m.type==='info'){st.textContent=m.text;btn.disabled=false;}
  else if(m.type==='warn'){const d=document.createElement('div');d.className='warn';d.textContent='⚠ '+m.text;hist.appendChild(d);hist.scrollTop=hist.scrollHeight;}
  else if(m.type==='error'){st.textContent='⚠ '+m.text;btn.disabled=false;}
  else if(m.type==='modelStatus'){
    modelName.textContent=m.text;
    if(m.isLoading){overlay.classList.add('active');loadTxt.textContent=m.text;btn.disabled=true;inp.disabled=true;}
    else{overlay.classList.remove('active');btn.disabled=false;inp.disabled=false;}
  }
});
inp.focus();
</script>
</body></html>`;
    }
}

// ── Extension lifecycle ───────────────────────────────────────────────────────
function activate(context) {
    const provider = new CortexChatViewProvider(context);
    context.subscriptions.push(
        vscode.window.registerWebviewViewProvider('cortex.chatView', provider, {
            webviewOptions: { retainContextWhenHidden: true }
        })
    );

    // cortex.chat command — opens/focuses the sidebar panel
    context.subscriptions.push(
        vscode.commands.registerCommand('cortex.chat', () => {
            vscode.commands.executeCommand('workbench.view.extension.cortex-panel')
                .then(() => provider.focus(), () => provider.focus());
        })
    );

    // cortex.selectModel command — QuickPick from KNOWN_MODELS presets + on-disk files
    context.subscriptions.push(
        vscode.commands.registerCommand('cortex.selectModel', async () => {
            const port = await findLocalPort();
            const available = port ? await listModels(port) : [];

            const items = [];
            // 1. On-disk files (✅ downloaded)
            for (const f of available) {
                // Try to match against a preset using the quant tag
                const preset = KNOWN_MODELS.find(m => {
                    const p = parseModelId(m.id);
                    return p.quant ? f.toUpperCase().includes(p.quant.toUpperCase()) && f.endsWith('.gguf') : p.file === f;
                });
                items.push({
                    label: preset ? preset.label : f,
                    detail: preset ? preset.id : f,
                    description: '✅ downloaded',
                    id: preset ? preset.id : f
                });
            }
            // 2. Presets not yet on disk (☁ will download)
            for (const m of KNOWN_MODELS) {
                const { quant } = parseModelId(m.id);
                const onDisk = quant
                    ? available.some(f => f.toUpperCase().includes(quant.toUpperCase()))
                    : available.includes(parseModelId(m.id).file);
                if (!onDisk) {
                    items.push({ label: m.label, detail: m.id, description: '☁ will download', id: m.id });
                }
            }
            // 3. Custom / paste URL
            items.push({
                label: '✏️  Enter HuggingFace ID or URL…',
                detail: 'e.g.  unsloth/Qwen3-4B-GGUF:Q4_K_M  •  org/repo/file.gguf  •  https://huggingface.co/...',
                description: '',
                id: null
            });

            const pick = await vscode.window.showQuickPick(items, {
                placeHolder: 'Search models…',
                title: 'Cortex: Select Model',
                matchOnDetail: true
            });
            if (!pick) return;

            let chosenId = pick.id;
            if (!chosenId) {
                chosenId = await vscode.window.showInputBox({
                    prompt: 'Enter HuggingFace ID or URL',
                    placeHolder: 'unsloth/Qwen3-4B-GGUF:Q4_K_M',
                    value: vscode.workspace.getConfiguration('cortexChat').get('modelId', '')
                });
                if (!chosenId) return;
            }

            // Normalise full URL → org/repo:path is preserved as-is; org/repo/file.gguf stays
            const parsed = parseModelId(chosenId);
            const normalised = parsed.quant
                ? `${parsed.repo}:${parsed.quant}`           // keep short form
                : parsed.repo ? `${parsed.repo}/${parsed.file}` : parsed.file;

            // Suppress auto-reload — load manually below
            await vscode.workspace.getConfiguration('cortexChat').update(
                'modelId', normalised, vscode.ConfigurationTarget.Global
            );
            await provider.loadModel(normalised);
        })
    );

    // Auto-reload when modelId setting changes directly in Settings UI
    context.subscriptions.push(
        vscode.workspace.onDidChangeConfiguration(async e => {
            if (e.affectsConfiguration('cortexChat.modelId')) {
                const newId = vscode.workspace.getConfiguration('cortexChat').get('modelId', '');
                if (newId) await provider.loadModel(newId);
            }
        })
    );

    // Show current model in panel on startup (best-effort)
    findLocalPort().then(port => {
        const id = vscode.workspace.getConfiguration('cortexChat')
            .get('modelId', 'unsloth/Qwen3-1.7B-GGUF/Qwen3-1.7B-Q4_K_M.gguf');
        provider.postModelStatus(port ? id : '⚠ proxy offline', false);
    });

    // Status bar shortcut
    const statusBar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 500);
    statusBar.command = 'cortex.chat';
    statusBar.text = '$(zap) Cortex';
    statusBar.tooltip = 'Open Cortex Chat panel';
    statusBar.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground');
    statusBar.show();
    context.subscriptions.push(statusBar);
}

function deactivate() {}

module.exports = { activate, deactivate };

