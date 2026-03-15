let vscode = null;
try {
  vscode = require('vscode');
} catch (_) {
  vscode = null;
}
const childProcess = require('child_process');
const fs = require('fs');
const http = require('http');

// ─────────────────────────────────────────────────────────────────────────────
// CORTEX CHAT EXTENSION — Thin Client
//
// All persistent state (queue, inference settings) lives in cortex-sync at
// 127.0.0.1:47474.  The extension is a pure UI shell: it renders a webview that
// talks directly to the REST API and opens the IDE chat panel.
// ─────────────────────────────────────────────────────────────────────────────

const SYNC_BASE = 'http://127.0.0.1:47474';
const DEFAULT_NORMALIZE_PROMPT = 'You are a faithful technical translator. Translate the following text to English. Preserve ALL content, structure, bullet points, section headings, numbered lists, code blocks, and technical details exactly. Do not summarize, compress, or omit any information. Do not add commentary. Output ONLY the translated text.';
const DEFAULT_ANSWER_TRANSLATE_PROMPT = 'You are a precise technical translator for developer chat answers. Translate the assistant answer into {{origin_language}}. Preserve code blocks, inline code, file paths, commands, API names, identifiers, markdown structure, and technical terminology exactly when translating them would reduce correctness. Do not explain, summarize, or add commentary. Output ONLY the translated answer.';
const LEGACY_SYNC_EXTENSION_ID = 'Hero.cortex-antigravity-bridge';
const LEGACY_SYNC_REMOVAL_STATE_KEY = 'cortex.legacySyncExtensionRemovedV1';
const CLIPBOARD_POLL_MS = 1500;
const SMART_CHUNK_CHAR_LIMIT = 300;
const CHAT_OPEN_DELAY_MS = 220;
const CHAT_SUBMIT_DELAY_MS = 280;

// ── IDE presets — ordered list of command attempts per IDE ──────────────────────
// VS Code Copilot: workbench.action.chat.open with { query } auto-fills AND submits.
// All other IDEs: commands here are used to OPEN/FOCUS the chat only.
//   Text is inserted via clipboard paste, then submitted via submitAttemptsForIde.
// For IDEs not based on VS Code (Zed), the array is empty → clipboard fallback.
const IDE_PRESETS = {
    vscode:       { label: 'VS Code — Copilot Chat', direct: true, attempts: [
                      { cmd: 'workbench.action.chat.open', arg: 'query' },
                  ] },
    cursor:       { label: 'Cursor AI', attempts: [
            { cmd: 'composer.startComposerPrompt' },
            { cmd: 'composer.newAgentChat'       },
            { cmd: 'workbench.panel.chat.view.copilot.focus' },
            { cmd: 'workbench.action.chat.open'  },
            { cmd: 'aichat.newchataction'        },
                  ] },
    windsurf:     { label: 'Windsurf (Codeium)', attempts: [
            { cmd: 'windsurf.prioritized.chat.openNewConversation' },
            { cmd: 'windsurf.prioritized.chat.open' },
                      { cmd: 'workbench.action.chat.open'  },
                  ] },
    trae:         { label: 'Trae AI', attempts: [
                      { cmd: 'marscode.chat.open'          },   // open/focus only
                      { cmd: 'workbench.action.chat.open'  },
                  ] },
    antigravity:  { label: 'Antigravity (Google)', attempts: [
                      { cmd: 'antigravity.toggleChatFocus' },   // opens AND focuses input
            { cmd: 'antigravity.openAgent'       },
                      { cmd: 'workbench.action.chat.open'  },
                  ] },
    zed:          { label: 'Zed', attempts: [] },
    continue_ext: { label: 'Continue extension', direct: true, attempts: [
                      { cmd: 'continue.focusContinueInputWithoutClear', arg: 'text' },
                      { cmd: 'workbench.action.chat.open',              arg: 'query' },
                  ] },
    custom:       { label: 'Custom / Other', attempts: [
                      { cmd: 'workbench.action.chat.open'  },
                  ] },
};

/// Detect which IDE preset to use based on vscode.env.appName.
function detectIdeKey() {
  const appName = ((vscode && vscode.env && vscode.env.appName) || '').toLowerCase();
  if (appName.includes('antigravity')) return 'antigravity';
  if (appName.includes('cursor'))      return 'cursor';
  if (appName.includes('windsurf'))    return 'windsurf';
  if (appName.includes('trae'))        return 'trae';
  if (appName.includes('zed'))         return 'zed';
  return 'vscode'; // VS Code and all other VS Code forks
}

const DEFAULT_IDE_SETTINGS = {
    normalizeMode:    'auto',      // 'auto' | 'always' | 'off'
    normalizeTimeout: 30,          // seconds
    normalizePrompt:  DEFAULT_NORMALIZE_PROMPT,
    chunkCharLimit:   800,         // chars per chunk (auto-tuned by probe)
  originLanguage:   'auto',
  translateAnswer:  true,
  answerTranslatePrompt: DEFAULT_ANSWER_TRANSLATE_PROMPT,
    thinkMode:        false,
    benchmarkText:    'แก้ไขไฟล์ apps/cortex-chat-ext/extension.js ให้เพิ่ม think mode โดยไม่แตะ package.json',
    benchmarkModels:  ['qwen3.5:2b', 'qwen3.5:4b'],
    autoClipboardSync: true,
};

function configuredIdeDefaults() {
  if (!vscode || !vscode.workspace || typeof vscode.workspace.getConfiguration !== 'function') {
    return Object.assign({}, DEFAULT_IDE_SETTINGS);
  }
  const config = vscode.workspace.getConfiguration('cortexChat');
  return Object.assign({}, DEFAULT_IDE_SETTINGS, {
    normalizePrompt: config.get('normalizePrompt', DEFAULT_IDE_SETTINGS.normalizePrompt),
    originLanguage: config.get('originLanguage', DEFAULT_IDE_SETTINGS.originLanguage),
    translateAnswer: config.get('translateAnswer', DEFAULT_IDE_SETTINGS.translateAnswer),
    answerTranslatePrompt: config.get('answerTranslatePrompt', DEFAULT_IDE_SETTINGS.answerTranslatePrompt),
    thinkMode: config.get('thinkMode', DEFAULT_IDE_SETTINGS.thinkMode),
  });
}

function clipboardFallbackMessage() {
  return 'Copied to clipboard and opened chat when possible. If the IDE did not submit automatically, paste and press Enter.';
}

function delay(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function getAvailableCommandSet() {
  if (!vscode || !vscode.commands || typeof vscode.commands.getCommands !== 'function') {
    return null;
  }
  try {
    return new Set(await vscode.commands.getCommands(true));
  } catch (_) {
    return null;
  }
}

function commandAvailable(available, commandId) {
  return !!commandId && (!available || available.has(commandId));
}

async function tryCommand(commandId, args, available) {
  if (!commandAvailable(available, commandId)) {
    return false;
  }
  try {
    await vscode.commands.executeCommand(commandId, args);
    return true;
  } catch (_) {
    return false;
  }
}

// Like tryCommand but bypasses the available-set check.
// Used for open/paste/submit where the command may be registered but not
// appear in vscode.commands.getCommands() (e.g. internal or fork-specific).
async function tryCommandForced(commandId, args) {
  if (!commandId || !vscode || !vscode.commands) return false;
  try {
    await vscode.commands.executeCommand(commandId, args);
    return true;
  } catch (_) {
    return false;
  }
}

async function tryTypeText(text) {
  if (!text || !vscode || !vscode.commands) return false;
  try {
    await vscode.commands.executeCommand('type', { text });
    return true;
  } catch (_) {
    return false;
  }
}

async function pressEnterKey() {
  if (process.platform === 'darwin') {
    try {
      await new Promise((resolve, reject) => {
        childProcess.execFile(
          'osascript',
          ['-e', 'tell application "System Events" to key code 36'],
          (error) => (error ? reject(error) : resolve())
        );
      });
      return true;
    } catch (_) {
      // fall through to command-based fallback below
    }
  }

  if (await tryCommandForced('lineBreakInsert')) return true;
  if (await tryTypeText('\r')) return true;
  if (await tryTypeText('\n')) return true;
  return false;
}

// Returns { cmd, args } pairs for IDEs that support direct fill+submit via command arg.
function openAttemptsForIde(ideKey, query) {
  const preset = IDE_PRESETS[ideKey] || IDE_PRESETS.vscode;
  return (preset.attempts || []).map((attempt) => ({
    cmd: attempt.cmd,
    args: attempt.arg ? { [attempt.arg]: query } : undefined,
  }));
}

// Returns commands that open/focus the chat INPUT (no query arg, just focus).
function focusAttemptsForIde(ideKey) {
  const cmds = [];
  // IDE-specific focus commands first
  if (ideKey === 'antigravity') cmds.push('antigravity.toggleChatFocus', 'antigravity.openAgent');
  if (ideKey === 'windsurf')    cmds.push('windsurf.prioritized.chat.open', 'windsurf.prioritized.chat.openNewConversation');
  if (ideKey === 'trae')        cmds.push('marscode.chat.open');
  if (ideKey === 'cursor') {
    // Cursor-specific chat focus/open commands (composer/agent UI first)
    cmds.push(
      'composer.startComposerPrompt',
      'composer.newAgentChat',
      'workbench.panel.chat.view.copilot.focus',
      'aichat.newchataction',
      'workbench.action.openAgentsView',
      'workbench.action.chat.open'
    );
  }
  // Universal VS Code fallbacks
  cmds.push('workbench.action.chat.open', 'workbench.panel.chat.view.copilot.focus', 'workbench.panel.chat');
  // Deduplicate while preserving order
  const seen = new Set();
  return cmds.filter((c) => !seen.has(c) && seen.add(c)).map((c) => ({ cmd: c, args: undefined }));
}

// Returns submit command ids to try in order (used with tryCommandForced).
function submitAttemptsForIde(ideKey) {
  const attempts = [];
  // IDE-specific (tried first since forks may not have workbench.action.chat.*)
  if (ideKey === 'cursor') {
    attempts.push(
      'composer.sendToAgent',
      'composer.acceptComposerStep',
      'aichat.submit',
      'aichat.acceptInput',
      'aichat.sendMessage',
      'aichat.send'
    );
  }
  if (ideKey === 'windsurf')    attempts.push('windsurf.chat.submit', 'windsurf.chatPanel.submit');
  if (ideKey === 'trae')        attempts.push(
    'workbench.action.chat.submit',
    'workbench.action.chat.submitWithCodebase',
    'workbench.action.chat.submitWithoutDispatching',
    'icube.inlineChat.startChat',
    'marscode.chat.submit',
    'marscode.chatPanel.submit'
  );
  if (ideKey === 'antigravity') attempts.push('antigravity.chat.submit', 'antigravity.submitChat');
  // VS Code standard — works in forks that kept the chat framework
  attempts.push('workbench.action.chat.acceptInput', 'workbench.action.chat.submit');
  return attempts;
}

function pasteAttemptsForIde() {
  return [
    'editor.action.clipboardPasteAction',
    'paste',
  ];
}

async function openChatAndSubmit(query) {
  const ideKey = detectIdeKey();
  const available = await getAvailableCommandSet();
  const preset = IDE_PRESETS[ideKey] || IDE_PRESETS.custom;

  // ── DIRECT PATH: VS Code Copilot & Continue.dev ────────────────────────────
  // These IDEs accept a query arg in their open command and auto-submit it.
  if (preset.direct) {
    const directAttempts = openAttemptsForIde(ideKey, query);
    for (const attempt of directAttempts) {
      if (await tryCommand(attempt.cmd, attempt.args, available)) {
        return true; // command filled AND submitted the query
      }
    }
    // direct failed → fall through to clipboard path below
  }

  // ── CLIPBOARD PATH: all other IDEs (Cursor, Windsurf, Trae, Antigravity…) ──
  // 1. Write query to clipboard
  // 2. Open/focus the chat input (IDE-specific focus command)
  // 3. Paste from clipboard into focused input
  // 4. Submit via IDE-specific or standard command
  let originalClipboard = '';
  try { originalClipboard = await vscode.env.clipboard.readText(); } catch (_) {}

  try {
    await vscode.env.clipboard.writeText(query || '');

    // Step 2: open and focus the chat input
    for (const attempt of focusAttemptsForIde(ideKey)) {
      if (await tryCommandForced(attempt.cmd, attempt.args)) break;
    }
    await delay(CHAT_OPEN_DELAY_MS);

    // Step 3: paste into focused input
    for (const cmd of pasteAttemptsForIde()) {
      if (await tryCommandForced(cmd)) break;
    }
    await delay(CHAT_SUBMIT_DELAY_MS);

    // Step 4: submit — tryCommandForced bypasses available-set check
    for (const cmd of submitAttemptsForIde(ideKey)) {
      if (await tryCommandForced(cmd)) return true;
    }

    // Final fallback for IDEs that submit on a real Enter press but do not
    // expose a stable public submit command in the registry.
    await delay(80);
    if (await pressEnterKey()) return true;
  } catch (_) {
    // fall through to clipboard notice
  } finally {
    if (originalClipboard) {
      setTimeout(() => vscode.env.clipboard.writeText(originalClipboard).catch(() => {}), 1200);
    }
  }

  return false;
}

function getNonce() {
  return Math.random().toString(36).slice(2) + Math.random().toString(36).slice(2);
}

function getActiveEditorContext() {
  if (!vscode || !vscode.window || !vscode.window.activeTextEditor) {
    return { activeFile: '', languageId: '' };
  }
  const editor = vscode.window.activeTextEditor;
  const document = editor && editor.document;
  if (!document) {
    return { activeFile: '', languageId: '' };
  }
  const activeFile = document.uri && document.uri.scheme === 'file'
    ? document.uri.fsPath
    : (document.uri ? document.uri.toString() : '');
  return {
    activeFile: activeFile || '',
    languageId: document.languageId || '',
  };
}

function cliCandidatesForCurrentIde() {
  const appName = ((vscode && vscode.env && vscode.env.appName) || '').toLowerCase();
  if (appName.includes('cursor')) {
    return ['cursor', '/Applications/Cursor.app/Contents/Resources/app/bin/cursor'];
  }
  if (appName.includes('windsurf')) {
    return ['windsurf', '/Applications/Windsurf.app/Contents/Resources/app/bin/windsurf'];
  }
  if (appName.includes('codium')) {
    return ['codium', '/Applications/VSCodium.app/Contents/Resources/app/bin/codium'];
  }
  if (appName.includes('insiders')) {
    return ['code-insiders', '/Applications/Visual Studio Code - Insiders.app/Contents/Resources/app/bin/code-insiders'];
  }
  if (appName.includes('openvscode')) {
    return ['openvscode-server'];
  }
  return ['code', '/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code'];
}

function resolveCliBinary(candidates) {
  for (const candidate of candidates) {
    if (!candidate) {
      continue;
    }
    if (candidate.includes('/') && fs.existsSync(candidate)) {
      return candidate;
    }
    const probe = childProcess.spawnSync('which', [candidate], { encoding: 'utf8' });
    if (probe.status === 0) {
      const resolved = (probe.stdout || '').trim();
      if (resolved) {
        return resolved;
      }
    }
  }
  return '';
}

async function removeLegacySyncExtension(context) {
  if (!vscode || !vscode.extensions || !vscode.extensions.getExtension(LEGACY_SYNC_EXTENSION_ID)) {
    return;
  }
  if (context.globalState.get(LEGACY_SYNC_REMOVAL_STATE_KEY, false)) {
    return;
  }

  const cli = resolveCliBinary(cliCandidatesForCurrentIde());
  if (!cli) {
    return;
  }

  try {
    await new Promise((resolve, reject) => {
      childProcess.execFile(
        cli,
        ['--uninstall-extension', LEGACY_SYNC_EXTENSION_ID],
        { timeout: 15000 },
        (error) => error ? reject(error) : resolve()
      );
    });
    await context.globalState.update(LEGACY_SYNC_REMOVAL_STATE_KEY, true);
    void vscode.window.showInformationMessage(
      'Removed legacy cortex-sync Bridge to prevent duplicate history capture. Reload the window if it is still active.'
    );
  } catch (_) {
    void vscode.window.showWarningMessage(
      'Legacy cortex-sync Bridge is still installed. Remove Hero.cortex-antigravity-bridge to avoid duplicate history capture.'
    );
  }
}

// ── Sidebar WebView Provider ───────────────────────────────────────────────────
class CortexChatViewProvider {
    constructor(context) {
        this._context = context;
        this._view = null;
    }

  _proxyApiRequest(msg) {
    if (!this._view || !msg || !msg.requestId) {
      return;
    }

    const requestId = String(msg.requestId);
    const path = typeof msg.path === 'string' ? msg.path : '';
    const method = typeof msg.method === 'string' ? msg.method.toUpperCase() : 'GET';
    const headers = msg.headers && typeof msg.headers === 'object' ? msg.headers : {};
    const body = typeof msg.body === 'string' ? msg.body : null;
    const timeoutMs = Math.max(1000, Number(msg.timeoutMs) || 8000);

    const url = new URL(SYNC_BASE + path);
    const options = {
      hostname: url.hostname,
      port: Number(url.port) || 80,
      path: url.pathname + url.search,
      method,
      headers: Object.assign({}, headers),
    };

    if (body) {
      options.headers['Content-Length'] = Buffer.byteLength(body);
    }

    const send = (resolve) => {
      const req = http.request(options, (res) => {
        const chunks = [];
        res.on('data', (chunk) => chunks.push(chunk));
        res.on('end', () => {
          const bodyText = Buffer.concat(chunks).toString('utf8');
          resolve({ ok: res.statusCode >= 200 && res.statusCode < 300, status: res.statusCode, bodyText, error: null });
        });
        res.on('error', (e) => {
          resolve({ ok: false, status: 0, bodyText: '', error: e.message });
        });
      });

      req.setTimeout(timeoutMs, () => {
        req.destroy();
        resolve({ ok: false, status: 0, bodyText: '', error: `Backend request timed out after ${timeoutMs}ms` });
      });

      req.on('error', (e) => {
        const msg2 = e.code === 'ECONNREFUSED' || e.code === 'ENOENT'
          ? `Cortex sync is not running. Start cortex-daemon or run cortex_sync.`
          : `Cortex sync backend unavailable (${e.code || e.message})`;
        resolve({ ok: false, status: 0, bodyText: '', error: msg2 });
      });

      if (body) req.write(body);
      req.end();
    };

    new Promise(send).then((result) => {
      this._post({
        type: 'apiResponse',
        requestId,
        ok: result.ok,
        status: result.status,
        bodyText: result.bodyText,
        error: result.error || null,
      });
    });
  }

    resolveWebviewView(webviewView) {
        this._view = webviewView;
        webviewView.webview.options = { enableScripts: true };
        const wsPath = ((vscode.workspace.workspaceFolders || [])[0] || {})?.uri?.fsPath || '';
        const ideKey = detectIdeKey();
        const ideSettings = Object.assign({}, configuredIdeDefaults(),
            this._context.globalState.get('cortex.ideSettings', {}));
        webviewView.webview.html = this._html(wsPath, ideKey, ideSettings, webviewView.webview.cspSource);

        webviewView.webview.onDidReceiveMessage(async msg => {
            if (msg.type === 'openChat') {
                const query = msg.query || '';
            const sent = await openChatAndSubmit(query);
            if (!sent) {
              await vscode.env.clipboard.writeText(query);
              this._post({ type: 'info', text: clipboardFallbackMessage() });
            }
            } else if (msg.type === 'saveIdeSettings') {
                await this._context.globalState.update('cortex.ideSettings', msg.settings);
                this._post({ type: 'ideSettingsSaved' });
            } else if (msg.type === 'apiRequest') {
              await this._proxyApiRequest(msg);
            } else if (msg.type === 'getEditorContext') {
              this._post({
                type: 'editorContextResponse',
                requestId: String(msg.requestId || ''),
                context: getActiveEditorContext(),
              });
            } else if (msg.type === 'webviewError') {
              vscode.window.showErrorMessage('Cortex Chat webview failed: ' + (msg.text || 'unknown error'));
            }
        });
    }

    _post(msg) { if (this._view) this._view.webview.postMessage(msg); }
    focus()    { if (this._view) this._view.show(true); }

    _html(wsPath = '', ideKey = 'vscode', ideSettings = {}, cspSource = 'vscode-webview:') {
        const mergedIde = Object.assign({}, DEFAULT_IDE_SETTINGS, ideSettings);
      const nonce = getNonce();
        const CSS = [
            '*{box-sizing:border-box;margin:0;padding:0}',
            'body{display:flex;flex-direction:column;height:100vh;overflow:hidden;',
            '  font-family:var(--vscode-font-family);font-size:var(--vscode-font-size);',
            '  color:var(--vscode-foreground);background:transparent}',
            '::-webkit-scrollbar{width:5px}',
            '::-webkit-scrollbar-track{background:transparent}',
            '::-webkit-scrollbar-thumb{background:var(--vscode-scrollbarSlider-background,rgba(128,128,128,.3));border-radius:3px}',
            '#tab-bar{display:flex;flex-shrink:0;border-bottom:1px solid var(--vscode-input-border,rgba(128,128,128,.25))}',
            '.tab-btn{flex:1;background:transparent;border:none;border-bottom:2px solid transparent;',
            '  padding:7px 4px 5px;font-size:11px;font-weight:600;cursor:pointer;',
            '  color:var(--vscode-descriptionForeground)}',
            '.tab-btn:hover{color:var(--vscode-foreground)}',
            '.tab-btn.active{color:var(--vscode-foreground);border-bottom-color:var(--vscode-button-background,#007acc)}',
            '.tab-panel{display:none;flex-direction:column;flex:1;min-height:0;overflow:hidden}',
            '.tab-panel.active{display:flex}',
            '#chat-footer{display:flex;flex-direction:column;gap:4px;flex-shrink:0;padding:4px 8px 8px}',
            '#status{font-size:11px;color:var(--vscode-descriptionForeground);min-height:15px;padding:2px 8px 0;transition:opacity .25s ease}',
            '#status.warn{color:#e8a000}',
            'textarea{width:100%;resize:none;',
            '  background:var(--vscode-input-background);color:var(--vscode-input-foreground);',
            '  border:1px solid var(--vscode-input-border,transparent);border-radius:4px;',
            '  padding:6px;font-family:var(--vscode-font-family);font-size:var(--vscode-font-size);',
            '  outline:none;line-height:1.4}',
            'textarea:focus{border-color:var(--vscode-focusBorder,#007acc)}',
            '.primary-btn{background:var(--vscode-button-background);color:var(--vscode-button-foreground);',
            '  border:none;border-radius:4px;padding:6px 10px;cursor:pointer;font-size:12px;font-weight:600;width:100%}',
            '.primary-btn:hover{background:var(--vscode-button-hoverBackground)}',
            '.primary-btn:disabled{opacity:.45;cursor:default}',
            '.hint{font-size:10px;color:var(--vscode-descriptionForeground);text-align:center;opacity:.6}',
            '#queue-section{flex-shrink:0}',
            '#queue-header{display:none;align-items:center;justify-content:space-between;padding:4px 8px 2px}',
            '#queue-header.visible{display:flex}',
            '#queue-count{font-size:10px;font-weight:700;text-transform:uppercase;letter-spacing:.6px;',
            '  color:var(--vscode-descriptionForeground);opacity:.65}',
            '#clear-all-btn{background:none;border:none;cursor:pointer;font-size:10px;',
            '  color:var(--vscode-descriptionForeground);opacity:.5;padding:2px 5px;border-radius:3px}',
            '#clear-all-btn:hover{opacity:.9;background:var(--vscode-list-hoverBackground,rgba(128,128,128,.1))}',
            '#queue-list-wrap{overflow-y:auto;padding:2px 8px 6px;display:flex;flex-direction:column;gap:7px;max-height:230px}',
            '#queue-empty{padding:16px 8px;text-align:center;color:var(--vscode-descriptionForeground);',
            '  font-size:11px;opacity:.5;display:none}',
            '#load-status{font-size:11px;color:var(--vscode-descriptionForeground);padding:3px 8px;opacity:.55;flex-shrink:0;min-height:16px}',
            '.queue-item{background:var(--vscode-editorWidget-background,var(--vscode-input-background));',
            '  border:1px solid var(--vscode-input-border,rgba(128,128,128,.2));border-radius:5px;overflow:hidden}',
            '.queue-item.syncing{opacity:.55;pointer-events:none}',
            '.queue-item.has-error{border-color:var(--vscode-inputValidation-errorBorder,#be1100)}',
            '.item-header{padding:5px 8px 2px}',
            '.item-intent{font-size:11px;font-weight:500;line-height:1.4;overflow:hidden;',
            '  display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical}',
            '.item-meta{display:flex;align-items:center;flex-wrap:wrap;gap:3px;margin-top:3px}',
            '.meta-badge{display:inline-flex;align-items:center;gap:3px;font-size:10px;',
            '  background:var(--vscode-badge-background,rgba(128,128,128,.15));',
            '  color:var(--vscode-badge-foreground,var(--vscode-descriptionForeground));',
            '  border-radius:3px;padding:1px 4px;max-width:120px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}',
            '.meta-time{font-size:10px;color:var(--vscode-descriptionForeground);opacity:.5;margin-left:auto;white-space:nowrap}',
            '.item-answer{padding:3px 8px 4px}',
            '.answer-label{font-size:10px;text-transform:uppercase;letter-spacing:.5px;',
            '  color:var(--vscode-descriptionForeground);opacity:.6;margin-bottom:2px}',
            '.answer-textarea{min-height:56px}',
            '.item-error{font-size:11px;color:var(--vscode-inputValidation-errorForeground,#f48771);',
            '  padding:0 8px 4px;display:none}',
            '.item-error.visible{display:block}',
            '.item-actions{display:flex;gap:4px;padding:0 8px 6px}',
            '.btn{display:inline-flex;align-items:center;justify-content:center;gap:3px;',
            '  border:none;border-radius:4px;cursor:pointer;font-size:11px;font-weight:600;',
            '  padding:4px 8px;white-space:nowrap;line-height:1}',
            '.btn:disabled{opacity:.4;cursor:default}',
            '.btn-paste{background:var(--vscode-button-secondaryBackground,rgba(128,128,128,.15));',
            '  color:var(--vscode-button-secondaryForeground,var(--vscode-foreground));flex:1}',
            '.btn-paste:hover:not(:disabled){background:var(--vscode-button-secondaryHoverBackground,rgba(128,128,128,.25))}',
            '.btn-sync{background:var(--vscode-button-background);color:var(--vscode-button-foreground);flex:1}',
            '.btn-sync:hover:not(:disabled){background:var(--vscode-button-hoverBackground)}',
            '.btn-discard{background:transparent;color:var(--vscode-descriptionForeground);',
            '  border:1px solid var(--vscode-input-border,rgba(128,128,128,.3));flex:0 0 auto;opacity:.65}',
            '.btn-discard:hover:not(:disabled){opacity:1;color:var(--vscode-errorForeground,#f48771);',
            '  border-color:var(--vscode-errorForeground,#f48771)}',
            '@keyframes spin{to{transform:rotate(360deg)}}',
            '.spinner{width:10px;height:10px;border:2px solid currentColor;border-top-color:transparent;',
            '  border-radius:50%;animation:spin .7s linear infinite;display:inline-block;vertical-align:middle}',
            '#hist-toolbar{display:flex;align-items:center;justify-content:space-between;padding:5px 8px 3px;flex-shrink:0}',
            '#hist-project-label{font-size:10px;color:var(--vscode-descriptionForeground);opacity:.55;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:185px}',
            '#hist-groups{flex:1;overflow-y:auto;display:flex;flex-direction:column;gap:10px;padding:4px 8px 4px}',
            '.hist-group{display:flex;flex-direction:column;gap:5px}',
            '.hist-group-title{font-size:10px;font-weight:700;text-transform:uppercase;letter-spacing:.7px;color:var(--vscode-descriptionForeground);opacity:.65}',
            '.icon-btn{background:none;border:none;cursor:pointer;font-size:13px;color:var(--vscode-descriptionForeground);padding:2px 5px;border-radius:3px;line-height:1}',
            '.icon-btn:hover{background:var(--vscode-list-hoverBackground,rgba(128,128,128,.1))}',
            '.hist-list{display:flex;flex-direction:column;gap:5px}',
            '#hist-load-status{font-size:11px;color:var(--vscode-descriptionForeground);padding:3px 8px;opacity:.55;flex-shrink:0;min-height:14px}',
            '.hist-item{background:var(--vscode-editorWidget-background,var(--vscode-input-background));',
            '  border:1px solid var(--vscode-input-border,rgba(128,128,128,.2));border-radius:5px;',
            '  padding:6px 8px;display:flex;flex-direction:column;gap:3px}',
            '.hist-item.pending{border-color:#d9a441;background:color-mix(in srgb, var(--vscode-editorWidget-background,var(--vscode-input-background)) 88%, #d9a441 12%)}',
            '.hist-item.synced{border-color:var(--vscode-input-border,rgba(128,128,128,.25))}',
            '.hist-item:hover{border-color:var(--vscode-focusBorder,#007acc);cursor:pointer}',
            '.hist-intent{font-size:12px;line-height:1.4;overflow:hidden;',
            '  display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical}',
            '.hist-row{display:flex;align-items:center;justify-content:space-between;gap:4px;margin-top:2px}',
            '.hist-top{display:flex;align-items:flex-start;justify-content:space-between;gap:6px}',
            '.hist-top .hist-intent{flex:1}',
            '.hist-normalized{font-size:10px;color:var(--vscode-descriptionForeground);',
            '  font-family:var(--vscode-editor-font-family,monospace);opacity:.7;',
            '  overflow:hidden;text-overflow:ellipsis;white-space:nowrap;flex:1}',
            '.hist-time{font-size:10px;color:var(--vscode-descriptionForeground);opacity:.45;white-space:nowrap;flex-shrink:0}',
            '.badge-pending{display:inline-flex;align-items:center;gap:4px;font-size:10px;font-weight:700;padding:2px 6px;border-radius:999px;background:rgba(217,164,65,.18);color:#d9a441;white-space:nowrap;flex-shrink:0}',
            '.badge-synced{display:inline-flex;align-items:center;gap:4px;font-size:10px;font-weight:700;padding:2px 6px;border-radius:999px;background:rgba(145,199,104,.16);color:#91c768;white-space:nowrap;flex-shrink:0}',
            '.hist-del{background:none;border:none;cursor:pointer;font-size:11px;',
            '  color:var(--vscode-descriptionForeground);opacity:.4;padding:0 2px;line-height:1}',
            '.hist-del:hover{opacity:1;color:var(--vscode-errorForeground,#f48771)}',
            '#settings-form{padding:10px;display:flex;flex-direction:column;gap:8px;overflow-y:auto;flex:1}',
            '.settings-section-title{font-size:10px;font-weight:700;text-transform:uppercase;letter-spacing:.7px;',
            '  color:var(--vscode-descriptionForeground);opacity:.65;padding-bottom:5px;',
            '  border-bottom:1px solid var(--vscode-input-border,rgba(128,128,128,.2))}',
            '.settings-group{display:flex;flex-direction:column;gap:3px}',
            '.settings-label{font-size:11px;font-weight:600;color:var(--vscode-foreground)}',
            '.settings-input,.settings-select{background:var(--vscode-input-background);',
            '  color:var(--vscode-input-foreground);border:1px solid var(--vscode-input-border,rgba(128,128,128,.2));',
            '  border-radius:4px;padding:5px 7px;font-family:var(--vscode-font-family);font-size:var(--vscode-font-size);',
            '  outline:none;width:100%}',
            '.settings-input:focus,.settings-select:focus{border-color:var(--vscode-focusBorder,#007acc)}',
            '.settings-hint{font-size:9px;color:var(--vscode-descriptionForeground);opacity:.5;line-height:1.3}',
            '#settings-notice{text-align:center;font-size:11px;color:var(--vscode-descriptionForeground);min-height:14px}',
            '.settings-inline-actions{display:flex;gap:6px;align-items:center}',
            '.settings-inline-actions .primary-btn{width:auto;flex:1}',
            '.ghost-btn{background:var(--vscode-button-secondaryBackground,rgba(128,128,128,.15));color:var(--vscode-button-secondaryForeground,var(--vscode-foreground));border:none;border-radius:4px;padding:6px 10px;cursor:pointer;font-size:11px;font-weight:600}',
            '.ghost-btn:hover{background:var(--vscode-button-secondaryHoverBackground,rgba(128,128,128,.22))}',
            '.benchmark-model-row{display:flex;gap:6px;align-items:center}',
            '.benchmark-model-row .settings-input{flex:1}',
            '#benchmark-results{display:flex;flex-direction:column;gap:6px;padding-bottom:6px}',
            '.benchmark-card{border:1px solid var(--vscode-input-border,rgba(128,128,128,.2));border-radius:6px;padding:7px;background:var(--vscode-editorWidget-background,var(--vscode-input-background));display:flex;flex-direction:column;gap:4px}',
            '.benchmark-card.error{border-color:var(--vscode-inputValidation-errorBorder,#be1100)}',
            '.benchmark-title{display:flex;align-items:center;justify-content:space-between;gap:8px;font-size:11px;font-weight:700}',
            '.benchmark-meta{font-size:10px;color:var(--vscode-descriptionForeground);opacity:.75;display:flex;flex-wrap:wrap;gap:8px}',
            '.benchmark-output{font-size:11px;line-height:1.4;font-family:var(--vscode-editor-font-family,monospace);white-space:pre-wrap;word-break:break-word}',
            '.hint-error{font-size:9px;color:var(--vscode-errorForeground,#f87171);line-height:1.3}',
            '.ghost-btn:disabled{opacity:.4;cursor:not-allowed;pointer-events:none}',
        ].join('\n');

        const BODY = [
            '<div id="tab-bar">',
            '  <button class="tab-btn active" data-tab="chat">&#x26A1; Chat</button>',
            '  <button class="tab-btn" data-tab="hist">&#x1F4DC; History</button>',
            '  <button class="tab-btn" data-tab="settings">&#x2699;&#xFE0F; Settings</button>',
            '</div>',
            '<div id="chat-tab" class="tab-panel active">',
            '  <div id="queue-section">',
            '    <div id="queue-header">',
            '      <span id="queue-count">Pending 0</span>',
            '      <button id="clear-all-btn">Clear all</button>',
            '    </div>',
            '    <div id="queue-list-wrap"><div id="queue-list"></div></div>',
            '    <div id="queue-empty">No pending items &#x2014; send a prompt below.</div>',
            '  </div>',
            '  <div id="load-status"></div>',
            '  <div id="chat-footer">',
            '    <div id="status"></div>',
            '    <textarea id="inp" rows="3" placeholder="Describe what you need&#10;Ctrl+Enter to send"></textarea>',
            '    <button class="primary-btn" id="btn" type="button">&#x26A1; Send to Chat</button>',
            '    <div class="hint">Ctrl+Enter / &#x2318;+Enter to send</div>',
            '  </div>',
            '</div>',
            '<div id="hist-tab" class="tab-panel">',
            '  <div id="hist-toolbar">',
            '    <span id="hist-project-label"></span>',
            '    <button id="hist-refresh-btn" class="icon-btn" title="Refresh">&#x21bb;</button>',
            '  </div>',
            '  <div id="hist-groups">',
            '    <div class="hist-group">',
            '      <div class="hist-group-title">Pending</div>',
            '      <div id="hist-pending-list" class="hist-list"></div>',
            '    </div>',
            '    <div class="hist-group">',
            '      <div class="hist-group-title">Synced</div>',
            '      <div id="hist-synced-list" class="hist-list"></div>',
            '    </div>',
            '  </div>',
            '  <div id="hist-empty" style="display:none;padding:16px 8px;text-align:center;font-size:11px;color:var(--vscode-descriptionForeground);opacity:.5">No history for this workspace yet.</div>',
            '  <div id="hist-load-status"></div>',
            '</div>',
            '<div id="settings-tab" class="tab-panel">',
            '  <div id="settings-form">',
            '    <div class="settings-section-title">Inference Provider</div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-provider">Provider</label>',
            '      <select id="s-provider" class="settings-select">',
            '        <option value="ollama">Ollama (Local)</option>',
            '        <option value="lmstudio">LM Studio (Local)</option>',
            '        <option value="jan">Jan (Local)</option>',
            '        <option value="gpt4all">GPT4All (Local)</option>',
            '        <option value="llamafile">Llamafile (Local)</option>',
            '        <option value="openai">OpenAI</option>',
            '        <option value="anthropic">Anthropic</option>',
            '        <option value="groq">Groq</option>',
            '        <option value="openrouter">OpenRouter</option>',
            '        <option value="custom">Custom</option>',
            '      </select>',
            '    </div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-url">Base URL</label>',
            '      <input id="s-url" class="settings-input" type="text" placeholder="http://127.0.0.1:11434" />',
            '      <p class="settings-hint" id="s-url-hint">Auto-filled when you change provider above.</p>',
            '    </div>',
            '    <div class="settings-group" id="s-apikey-group">',
            '      <label class="settings-label" for="s-apikey">API Key</label>',
            '      <input id="s-apikey" class="settings-input" type="password" placeholder="sk-... (leave blank for local)" />',
            '      <p class="settings-hint" id="s-apikey-hint">Leave blank for local providers.</p>',
            '    </div>',
            '    <div class="settings-group">',
            '      <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:3px">',
            '        <label class="settings-label" for="s-model-select" style="margin:0">Model</label>',
            '        <button id="s-model-refresh-btn" class="ghost-btn" type="button" style="padding:2px 8px;font-size:10px" title="Fetch available models from provider">&#x21BB; Refresh</button>',
            '      </div>',
            '      <select id="s-model-select" class="settings-select">',
            '        <option value="__custom__">— click Refresh to load models —</option>',
            '      </select>',
            '      <input id="s-model-custom" class="settings-input" type="text" placeholder="e.g. qwen3:1.7b" style="margin-top:5px" />',
            '      <p class="settings-hint" id="s-model-notice">Select from list or type a model ID manually.</p>',
            '    </div>',
            '    <div class="settings-section-title" style="margin-top:6px">Translation</div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-normalize">Normalize Prompts</label>',
            '      <select id="s-normalize" class="settings-select">',
            '        <option value="auto">Auto &#x2014; skip if already English</option>',
            '        <option value="always">Always translate to minimal English</option>',
            '        <option value="off">Disabled</option>',
            '      </select>',
            '      <p class="settings-hint">Auto skips likely-English input.</p>',
            '    </div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-norm-timeout">Normalize Timeout (s)</label>',
            '      <input id="s-norm-timeout" class="settings-input" type="number" min="5" max="120" placeholder="30" />',
            '      <p class="settings-hint">Wait longer for slower local models.</p>',
            '    </div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-chunk-limit">Chunk Size (chars)</label>',
            '      <div class="settings-inline-actions">',
            '        <input id="s-chunk-limit" class="settings-input" type="number" min="200" max="16000" placeholder="800" style="flex:1" />',
            '        <button id="auto-tune-btn" class="ghost-btn" type="button" title="Probe model context window and auto-set chunk size">&#x1F916; Auto Tune</button>',
            '      </div>',
            '      <p class="settings-hint" id="auto-tune-notice">Max chars per translation chunk. Auto Tune sets this from model context window.</p>',
            '    </div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-origin-language">Origin Prompt Language</label>',
            '      <select id="s-origin-language" class="settings-select">',
            '        <option value="auto">Auto detect from prompt</option>',
            '        <option value="english">English</option>',
            '        <option value="thai">Thai</option>',
            '        <option value="japanese">Japanese</option>',
            '        <option value="chinese">Chinese</option>',
            '        <option value="korean">Korean</option>',
            '        <option value="vietnamese">Vietnamese</option>',
            '        <option value="indonesian">Indonesian</option>',
            '        <option value="spanish">Spanish</option>',
            '        <option value="french">French</option>',
            '        <option value="german">German</option>',
            '        <option value="portuguese">Portuguese</option>',
            '        <option value="russian">Russian</option>',
            '        <option value="arabic">Arabic</option>',
            '        <option value="hindi">Hindi</option>',
            '      </select>',
            '      <p class="settings-hint">Used to translate agent answers back to the prompt language.</p>',
            '    </div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-norm-prompt">System Prompt (Translation)</label>',
            '      <textarea id="s-norm-prompt" class="settings-input" rows="4" placeholder="You are an expert technical translator..."></textarea>',
            '      <p class="settings-hint">Tune how aggressively text is compressed.</p>',
            '    </div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-answer-translate">Translate Agent Answers</label>',
            '      <select id="s-answer-translate" class="settings-select">',
            '        <option value="true">Enabled</option>',
            '        <option value="false">Disabled</option>',
            '      </select>',
            '    </div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-answer-prompt">System Prompt (Answer Translation)</label>',
            '      <textarea id="s-answer-prompt" class="settings-input" rows="4" placeholder="Translate the assistant answer into {{origin_language}}..."></textarea>',
            '      <p class="settings-hint">Supports {{origin_language}} placeholder.</p>',
            '    </div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-think-mode">Hybrid Mode (Reasoning Models)</label>',
            '      <select id="s-think-mode" class="settings-select">',
            '        <option value="false">Standard Model (No thinking)</option>',
            '        <option value="true">Reasoning Model (Allow thinking)</option>',
            '      </select>',
            '      <p class="settings-hint">Enable if using models that generate &lt;think&gt; tags.</p>',
            '    </div>',
            '    <div class="settings-section-title" style="margin-top:6px">Benchmark</div>',
            '    <div class="settings-group">',
            '      <label class="settings-label" for="s-benchmark-text">Benchmark Text</label>',
            '      <textarea id="s-benchmark-text" class="settings-input" rows="3" placeholder="Paste text to translate for model comparison"></textarea>',
            '      <p class="settings-hint">Use a real Thai technical request for useful results.</p>',
            '    </div>',
            '    <div class="settings-group">',
            '      <label class="settings-label">Benchmark Models</label>',
            '      <div id="benchmark-model-list"></div>',
            '      <div class="settings-inline-actions">',
            '        <button id="add-benchmark-model-btn" class="ghost-btn" type="button">+ Add Model</button>',
            '        <button id="run-benchmark-btn" class="primary-btn" type="button">Run Benchmark</button>',
            '      </div>',
            '      <p class="settings-hint">Runs models one by one and compares speed and memory.</p>',
            '    </div>',
            '    <div id="benchmark-status" class="settings-hint"></div>',
            '    <div id="benchmark-results"></div>',
            '    </div>',
            '    <button class="primary-btn" id="save-settings-btn" type="button">&#x1F4BE; Save Settings</button>',
            '    <p id="settings-notice"></p>',
            '  </div>',
            '</div>',
        ].join('\n');

        const syncBaseJs = JSON.stringify(SYNC_BASE);
        const wsPathJs = JSON.stringify(wsPath || '');
        const ideSettingsJs = JSON.stringify(mergedIde);
        const detectedIdeJs = JSON.stringify(ideKey || 'vscode');
        const JS = `(function(){
var _dbg=document.getElementById('_dbg');
if(_dbg)_dbg.style.display='none';
try{
var SYNC_BASE=${syncBaseJs};
var WS_PATH=${wsPathJs};
var DETECTED_IDE=${detectedIdeJs};
var IDE_SETTINGS=${ideSettingsJs};
var SMART_CHUNK_CHAR_LIMIT=IDE_SETTINGS.chunkCharLimit||800;
var CHAT_OPEN_DELAY_MS=220;
var CHAT_SUBMIT_DELAY_MS=280;
var api=acquireVsCodeApi();
var inp=document.getElementById('inp'),btn=document.getElementById('btn');
var st=document.getElementById('status');
var queueList=document.getElementById('queue-list');
var queueHeader=document.getElementById('queue-header');
var queueCount=document.getElementById('queue-count');
var queueEmpty=document.getElementById('queue-empty');
var loadStatus=document.getElementById('load-status');
var itemMap={};
var queueItems=[];
var pendingApi={};
var pendingHost={};
var statusTimer=0;
var lastClipboardText='';
var autoSyncInFlight=false;

var PROVIDER_DEFAULTS={
  ollama:      {url:'http://127.0.0.1:11434', requireKey:false},
  lmstudio:    {url:'http://127.0.0.1:1234',  requireKey:false},
  jan:         {url:'http://127.0.0.1:1337',  requireKey:false},
  gpt4all:     {url:'http://localhost:4891',  requireKey:false},
  llamafile:   {url:'http://127.0.0.1:8080',  requireKey:false},
  openai:      {url:'https://api.openai.com', requireKey:true},
  anthropic:   {url:'https://api.anthropic.com', requireKey:true},
  groq:        {url:'https://api.groq.com/openai', requireKey:true},
  openrouter:  {url:'https://openrouter.ai/api', requireKey:false},
  custom:      {url:'', requireKey:false}
};

function getModelValue(){
  var sel=document.getElementById('s-model-select');
  var inp=document.getElementById('s-model-custom');
  if(sel&&sel.value&&sel.value!=='__custom__')return sel.value;
  return inp?inp.value.trim():'';
}

function setModelValue(model){
  var sel=document.getElementById('s-model-select');
  var inp=document.getElementById('s-model-custom');
  if(!sel)return;
  var found=false;
  for(var i=0;i<sel.options.length;i++){
    if(sel.options[i].value===model&&model&&model!=='__custom__'){found=true;break;}
  }
  if(found){
    sel.value=model;
    if(inp)inp.style.display='none';
  }else{
    sel.value='__custom__';
    if(inp){inp.style.display='';inp.value=model||'';}
  }
}

function fetchModels(pendingModel){
  var sel=document.getElementById('s-model-select');
  var notice=document.getElementById('s-model-notice');
  var btn=document.getElementById('s-model-refresh-btn');
  if(!sel)return;
  var current=pendingModel!=null?pendingModel:getModelValue();
  if(btn)btn.disabled=true;
  if(notice){notice.textContent='Fetching models\u2026';notice.className='settings-hint';}
  apiFetch('/api/inference/models')
    .then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();})
    .then(function(d){
      if(!d.ok||!d.models||!d.models.length)throw new Error(d.error||'No models returned');
      sel.innerHTML='';
      d.models.forEach(function(m){
        var o=document.createElement('option');o.value=m;o.textContent=m;sel.appendChild(o);
      });
      var co=document.createElement('option');co.value='__custom__';co.textContent='\u270F Enter model ID manually\u2026';sel.appendChild(co);
      setModelValue(current);
      if(notice){notice.textContent=d.models.length+' models loaded';notice.className='settings-hint';}
    })
    .catch(function(e){
      if(!sel.querySelector('option[value="__custom__"]')){
        var co=document.createElement('option');co.value='__custom__';co.textContent='\u270F Enter model ID manually\u2026';sel.appendChild(co);
      }
      sel.value='__custom__';
      var inp=document.getElementById('s-model-custom');
      if(inp){inp.style.display='';if(current)inp.value=current;}
      if(notice){notice.textContent='Could not load models: '+e.message;notice.className='hint-error';}
    })
    .finally(function(){if(btn)btn.disabled=false;});
}

function onProviderChange(auto){
  var sel=document.getElementById('s-provider');
  var urlEl=document.getElementById('s-url');
  var keyHint=document.getElementById('s-apikey-hint');
  if(!sel)return;
  var p=sel.value;
  var def=PROVIDER_DEFAULTS[p]||PROVIDER_DEFAULTS.custom;
  if(urlEl){
    var cur=urlEl.value.trim();
    var isDefault=Object.keys(PROVIDER_DEFAULTS).some(function(k){return PROVIDER_DEFAULTS[k].url&&PROVIDER_DEFAULTS[k].url===cur;});
    if(!cur||isDefault)urlEl.value=def.url;
  }
  if(keyHint)keyHint.textContent=def.requireKey?'Required for this provider.':'Leave blank for local providers.';
  if(!auto)fetchModels(null);
}

function reportWebviewError(prefix, error){
  var message=prefix+(error&&error.message?': '+error.message:'');
  flashStatus(message,true,6000);
  try{api.postMessage({type:'webviewError',text:message,stack:error&&error.stack?String(error.stack):''});}catch(_){ }
}

window.addEventListener('error',function(ev){
  reportWebviewError('Webview error', ev.error||new Error(ev.message||'unknown error'));
});

window.addEventListener('unhandledrejection',function(ev){
  var reason=ev.reason instanceof Error?ev.reason:new Error(String(ev.reason||'promise rejected'));
  reportWebviewError('Unhandled rejection', reason);
});

/* tab switching */
var _tabBar=document.getElementById('tab-bar');
if(_tabBar)_tabBar.addEventListener('click',function(e){
  var b=e.target.closest('.tab-btn');if(!b)return;
  var tab=b.getAttribute('data-tab');
  document.querySelectorAll('.tab-btn').forEach(function(x){x.classList.toggle('active',x===b);});
  document.querySelectorAll('.tab-panel').forEach(function(p){p.classList.toggle('active',p.id===tab+'-tab');});
  if(tab==='settings')fetchSettings();
  if(tab==='hist')fetchHist();
});

/* helpers */
function esc(s){return String(s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;');}
function timeAgo(ts){var s=Math.floor((Date.now()-ts)/1000);if(s<60)return s+'s ago';var m=Math.floor(s/60);if(m<60)return m+'m ago';var h=Math.floor(m/60);return h<24?h+'h ago':Math.floor(h/24)+'d ago';}
function baseName(p){if(!p)return'';return p.replace(/\\\\/g,'/').split('/').pop();}

function flashStatus(message,isWarn,timeoutMs){
  if(!st)return;
  st.textContent=message||'';
  st.classList.toggle('warn',!!isWarn);
  st.style.opacity=message?1:0;
  if(statusTimer)clearTimeout(statusTimer);
  if(message&&timeoutMs){
    statusTimer=setTimeout(function(){
      if(st){
        st.textContent='';
        st.style.opacity=0;
        st.classList.remove('warn');
      }
    },timeoutMs);
  }
}

function apiFetch(path,opts,timeoutMs){
  return new Promise(function(resolve,reject){
    var ms=timeoutMs||8000;
    var requestId='req_'+Date.now().toString(36)+Math.random().toString(36).slice(2,8);
    var timer=setTimeout(function(){
      delete pendingApi[requestId];
      reject(new Error('Backend request timed out after '+ms+'ms'));
    },ms);
    pendingApi[requestId]={resolve:resolve,reject:reject,timer:timer};
    api.postMessage({
      type:'apiRequest',
      requestId:requestId,
      path:path,
      method:(opts&&opts.method)||'GET',
      headers:(opts&&opts.headers)||{},
      body:opts&&typeof opts.body==='string'?opts.body:undefined,
      timeoutMs:ms
    });
  });
}

function requestEditorContext(){
  return new Promise(function(resolve,reject){
    var requestId='host_'+Date.now().toString(36)+Math.random().toString(36).slice(2,8);
    var timer=setTimeout(function(){
      delete pendingHost[requestId];
      reject(new Error('Editor context timed out'));
    },3000);
    pendingHost[requestId]={resolve:resolve,reject:reject,timer:timer};
    api.postMessage({type:'getEditorContext',requestId:requestId});
  });
}

function uniqueStrings(values){
  var out=[];
  (values||[]).forEach(function(value){
    var text=String(value||'').trim();
    if(!text)return;
    if(out.indexOf(text)===-1)out.push(text);
  });
  return out;
}

function normalizedComparable(text){
  return String(text||'').trim().replace(/\s+/g,' ').toLowerCase();
}

function sourceIde(){
  var ide=DETECTED_IDE||IDE_SETTINGS.ideType||'vscode';
  if(ide==='antigravity')return 'antigravity';
  if(ide==='cursor')return 'cursor';
  if(ide==='windsurf')return 'windsurf';
  if(ide==='trae')return 'trae';
  if(ide==='zed')return 'zed';
  if(ide==='continue_ext')return 'continue';
  return 'vscode';
}

function integrationTags(languageId){
  var ide=DETECTED_IDE||IDE_SETTINGS.ideType||'vscode';
  var primaryTag='chat_extension';
  if(ide==='vscode')primaryTag='vscode_copilot';
  else if(ide==='cursor')primaryTag='cursor_ai';
  else if(ide==='windsurf')primaryTag='windsurf';
  else if(ide==='continue_ext')primaryTag='continue';
  else if(ide==='trae')primaryTag='trae_ai';
  else if(ide==='antigravity')primaryTag='antigravity';
  else if(ide==='zed')primaryTag='zed';
  return uniqueStrings([primaryTag,'auto_captured',languageId||'']);
}

function isLikelyEnglish(text){
  if(!text)return true;
  var ascii=0;
  for(var i=0;i<text.length;i++){
    if(text.charCodeAt(i)<=127)ascii++;
  }
  return ascii/text.length>0.85;
}

function splitIntoChunks(text, charLimit){
  var limit=charLimit||SMART_CHUNK_CHAR_LIMIT;
  var source=String(text||'').trim();
  if(!source)return [''];
  if(source.length<=limit)return [source];
  var chunks=[];
  var current='';
  var paragraphs=source.split(/\\n\\n+/);
  paragraphs.forEach(function(para){
    var lines=String(para||'').split('\\n');
    lines.forEach(function(line){
      var candidate=current?current+'\\n'+line:line;
      if(candidate.length>limit&&current.length>0){
        chunks.push(current.trim());
        current=line;
      }else{
        current=candidate;
      }
    });
    current+='\\n';
  });
  if(current.trim())chunks.push(current.trim());
  return chunks.filter(function(chunk){ return !!chunk; });
}

function detectOriginLanguage(text){
  var value=String(text||'').trim();
  if(!value)return 'english';
  if(/[\\u0E00-\\u0E7F]/.test(value))return 'thai';
  if(/[\\u3040-\\u30FF]/.test(value))return 'japanese';
  if(/[\\u4E00-\\u9FFF]/.test(value))return 'chinese';
  if(/[\\uAC00-\\uD7AF]/.test(value))return 'korean';
  if(/[\\u0400-\\u04FF]/.test(value))return 'russian';
  if(/[\\u0600-\\u06FF]/.test(value))return 'arabic';
  if(/[\\u0900-\\u097F]/.test(value))return 'hindi';
  return isLikelyEnglish(value)?'english':'english';
}

function resolveOriginLanguage(itemOrPrompt, promptText){
  if(typeof itemOrPrompt==='string'&&arguments.length===1){
    var configured=IDE_SETTINGS.originLanguage||'auto';
    return configured==='auto'?detectOriginLanguage(itemOrPrompt):configured;
  }
  var item=itemOrPrompt||{};
  if(item.origin_language)return item.origin_language;
  var configuredLanguage=IDE_SETTINGS.originLanguage||'auto';
  if(configuredLanguage!=='auto')return configuredLanguage;
  return detectOriginLanguage(promptText||item.intent||'');
}

function expandPromptTemplate(template, vars){
  var value=String(template||'');
  Object.keys(vars||{}).forEach(function(key){
    var pattern=new RegExp('{{\\s*'+key+'\\s*}}','g');
    value=value.replace(pattern,String(vars[key]||''));
  });
  return value;
}

function runTextTransform(text, systemPrompt){
  var timeoutMs=(IDE_SETTINGS.normalizeTimeout||30)*1000;
  var thinkEl=document.getElementById('s-think-mode');
  var thinkMode=thinkEl?thinkEl.value==='true':IDE_SETTINGS.thinkMode===true;
  return apiFetch('/api/chat/normalize',{
    method:'POST',
    headers:{'Content-Type':'application/json'},
    body:JSON.stringify({
      text:text,
      timeout_seconds:(IDE_SETTINGS.normalizeTimeout||30),
      system_prompt:systemPrompt,
      think_mode:thinkMode
    })
  },timeoutMs).then(function(r){
    if(!r.ok){
      return r.json().catch(function(){ return { error:'HTTP '+r.status }; }).then(function(body){
        throw new Error(body.error || ('HTTP '+r.status));
      });
    }
    return r.json();
  }).then(function(body){
    return body && body.normalized ? body.normalized : text;
  });
}

function normalizePromptSingle(text){
  var promptEl=document.getElementById('s-norm-prompt');
  var sysPrompt=promptEl&&promptEl.value.trim()?promptEl.value.trim():(IDE_SETTINGS.normalizePrompt||DEFAULT_NORMALIZE_PROMPT);
  return runTextTransform(text, sysPrompt);
}

function normalizePrompt(text){
  var mode=IDE_SETTINGS.normalizeMode||'auto';
  if(mode==='off')return Promise.resolve(text);
  if(mode==='auto'&&isLikelyEnglish(text))return Promise.resolve(text);
  var chunks=splitIntoChunks(text, SMART_CHUNK_CHAR_LIMIT);
  if(chunks.length===1){
    return normalizePromptSingle(text);
  }
  var results=[];
  var chain=Promise.resolve();
  chunks.forEach(function(chunk,index){
    chain=chain.then(function(){
      flashStatus('Translating chunk '+(index+1)+'/'+chunks.length+'…',false,0);
      return normalizePromptSingle(chunk).catch(function(){ return chunk; });
    }).then(function(normalizedChunk){
      results.push(normalizedChunk);
    });
  });
  return chain.then(function(){
    // Join chunks directly — no second compress pass (would lose content)
    return results.join(' ');
  });
}

function maybeTranslateAgentAnswer(item, decision){
  var translatedDecision=String(decision||'').trim();
  if(!translatedDecision)return Promise.resolve(translatedDecision);
  if(IDE_SETTINGS.translateAnswer!==true&&IDE_SETTINGS.translateAnswer!=='true')return Promise.resolve(translatedDecision);
  var originLanguage=resolveOriginLanguage(item, item&&item.intent);
  if(!originLanguage||originLanguage==='english')return Promise.resolve(translatedDecision);
  var promptEl=document.getElementById('s-answer-prompt');
  var template=promptEl&&promptEl.value.trim()?promptEl.value.trim():(IDE_SETTINGS.answerTranslatePrompt||DEFAULT_ANSWER_TRANSLATE_PROMPT);
  var systemPrompt=expandPromptTemplate(template, {
    origin_language: originLanguage,
  });
  var payload='Target language: '+originLanguage+'\\n\\nOriginal user prompt:\\n'+String((item&&item.intent)||'').trim()+'\\n\\nAssistant answer:\\n'+translatedDecision;
  return runTextTransform(payload, systemPrompt).catch(function(){
    return translatedDecision;
  });
}

function collectBenchmarkModels(){
  return Array.prototype.slice.call(document.querySelectorAll('.benchmark-model-input'))
    .map(function(el){ return el.value.trim(); })
    .filter(function(model){ return !!model; });
}

function renderBenchmarkModels(){
  var list=document.getElementById('benchmark-model-list');
  if(!list)return;
  var models=Array.isArray(IDE_SETTINGS.benchmarkModels)?IDE_SETTINGS.benchmarkModels.slice():[];
  if(!models.length){
    models=[getModelValue()?getModelValue():''];
  }
  list.innerHTML='';
  models.forEach(function(model,index){
    var row=document.createElement('div');
    row.className='benchmark-model-row';
    row.innerHTML='<input class="settings-input benchmark-model-input" data-bench-index="'+index+'" type="text" placeholder="qwen3.5:4b" value="'+esc(model)+'" />'+
      '<button class="ghost-btn benchmark-remove-btn" data-bench-remove="'+index+'" type="button">Remove</button>';
    list.appendChild(row);
  });
}

function syncBenchmarkModelsFromDom(){
  IDE_SETTINGS.benchmarkModels=collectBenchmarkModels();
}

function fmtBytes(v){
  if(v==null||isNaN(v))return '-';
  var units=['B','KB','MB','GB','TB'];
  var n=Number(v),u=0;
  while(n>=1024&&u<units.length-1){n/=1024;u++;}
  return (n>=10||u===0?Math.round(n):n.toFixed(1))+' '+units[u];
}

function renderBenchmarkResults(results){
  var root=document.getElementById('benchmark-results');
  if(!root)return;
  root.innerHTML='';
  (results||[]).forEach(function(result){
    var card=document.createElement('div');
    card.className='benchmark-card'+(result.ok?'':' error');
    var meta=[
      'Speed '+result.duration_ms+' ms',
      'Temp '+result.temperature,
      'RAM '+fmtBytes(result.loaded_size_bytes||result.model_size_bytes),
      'VRAM '+fmtBytes(result.vram_usage_bytes),
      result.total_duration_ms!=null?'Provider '+result.total_duration_ms+' ms':'',
      result.skipped_inference?'short-input map':''
    ].filter(Boolean).join(' · ');
    card.innerHTML='<div class="benchmark-title"><span>'+esc(result.model)+'</span><span>'+(result.ok?'OK':'ERR')+'</span></div>'+
      '<div class="benchmark-meta">'+esc(meta)+'</div>'+
      '<div class="benchmark-output">'+esc(result.ok?(result.normalized||''):(result.error||''))+'</div>';
    root.appendChild(card);
  });
}

function runBenchmark(){
  var statusEl=document.getElementById('benchmark-status');
  var textEl=document.getElementById('s-benchmark-text');
  var models=collectBenchmarkModels();
  if(!models.length){
    if(statusEl)statusEl.textContent='Add at least one model.';
    return;
  }
  var text=textEl?textEl.value.trim():'';
  if(!text){
    if(statusEl)statusEl.textContent='Enter benchmark text first.';
    return;
  }
  var promptEl=document.getElementById('s-norm-prompt');
  var thinkEl=document.getElementById('s-think-mode');
  var timeout=parseInt((document.getElementById('s-norm-timeout')||{}).value,10)||30;
  var provider=(document.getElementById('s-provider')||{}).value||'ollama';
  var url=((document.getElementById('s-url')||{}).value||'').trim();
  var apiKey=(document.getElementById('s-apikey')||{}).value||'';
  IDE_SETTINGS.benchmarkModels=models;
  IDE_SETTINGS.benchmarkText=text;
  if(statusEl)statusEl.textContent='Running benchmark…';
  renderBenchmarkResults([]);
  apiFetch('/api/chat/benchmark',{
    method:'POST',
    headers:{'Content-Type':'application/json'},
    body:JSON.stringify({
      text:text,
      models:models,
      timeout_seconds:timeout,
      system_prompt:promptEl&&promptEl.value.trim()?promptEl.value.trim():(IDE_SETTINGS.normalizePrompt||DEFAULT_NORMALIZE_PROMPT),
      think_mode:thinkEl?thinkEl.value==='true':IDE_SETTINGS.thinkMode===true,
      provider:provider,
      url:url,
      api_key:apiKey
    })
  },Math.max(timeout*1000,120000)).then(function(r){
    if(!r.ok){
      return r.json().catch(function(){ return { error:'HTTP '+r.status }; }).then(function(body){
        throw new Error(body.error||('HTTP '+r.status));
      });
    }
    return r.json();
  }).then(function(body){
    renderBenchmarkResults(body&&body.results?body.results:[]);
    if(statusEl)statusEl.textContent='Benchmark complete.';
  }).catch(function(err){
    if(statusEl)statusEl.textContent='Benchmark failed: '+err.message;
  });
}

/* queue visibility */
function updateQueueVisibility(){
  var n=queueItems.length;
  if(queueHeader)queueHeader.classList.toggle('visible',n>0);
  if(queueCount)queueCount.textContent='Pending '+n;
  if(queueEmpty)queueEmpty.style.display=n===0?'':'none';
}

function syncHistoryItem(item, decision, opts){
  var options=opts||{};
  var activeFile=options.activeFile!=null?options.activeFile:(item.active_file||item.activeFile||'');
  var languageId=options.languageId!=null?options.languageId:(item.language_id||item.languageId||'');
  return maybeTranslateAgentAnswer(item, decision).then(function(finalDecision){
    return apiFetch('/api/chat/history/'+encodeURIComponent(item.id)+'/sync',{
      method:'POST',
      headers:{'Content-Type':'application/json'},
      body:JSON.stringify({
        decision:finalDecision,
        source_ide:item.source_ide||sourceIde(),
        active_file:activeFile,
        language_id:languageId,
        tags:uniqueStrings((item.tags||[]).concat(languageId?[languageId]:[]).concat(item.origin_language?['origin_language:'+item.origin_language]:[])),
        files_touched:activeFile?[activeFile]:[],
        agent_model:item.agent_model||null
      })
    });
  });
}

function shouldAutoSyncClipboard(item, text){
  if(!item||!text||!IDE_SETTINGS.autoClipboardSync)return false;
  var trimmed=String(text||'').trim();
  if(!trimmed)return false;
  if(trimmed.length < 12 && !/[\\n.!?]/.test(trimmed))return false;
  var clip=normalizedComparable(trimmed);
  if(!clip)return false;
  if(clip===normalizedComparable(item.intent))return false;
  if(clip===normalizedComparable(item.normalized||''))return false;
  return true;
}

function maybeAutoSyncClipboard(text){
  if(autoSyncInFlight)return;
  var item=queueItems[0];
  if(!shouldAutoSyncClipboard(item,text))return;
  autoSyncInFlight=true;
  syncHistoryItem(item, String(text||'').trim())
    .then(function(r){
      if(!r.ok)throw new Error('HTTP '+r.status);
      return deleteQueueItem(item.id);
    })
    .then(function(){
      removeCard(item.id);
      fetchHist();
      flashStatus('Clipboard answer auto-synced.',false,3500);
    })
    .catch(function(err){
      flashStatus('Clipboard auto-sync skipped: '+err.message,true,4500);
    })
    .finally(function(){
      autoSyncInFlight=false;
    });
}

/* build queue card */
function buildCard(item){
  var el=document.createElement('div');
  el.className='queue-item';
  el.setAttribute('data-id',item.id);
  var af=item.active_file||item.activeFile||'';
  var lang=item.language_id||item.languageId||'';
  var originLang=item.origin_language||'';
  var ts=item.timestamp_ms||item.timestamp||0;
  var file=baseName(af);
  var fb=file?'<span class="meta-badge" title="'+esc(af)+'">&#x1F4C4; '+esc(file)+'</span>':'';
  var lb=lang?'<span class="meta-badge">'+esc(lang)+'</span>':'';
  var ob=originLang?'<span class="meta-badge">'+esc(originLang)+'</span>':'';
  el.innerHTML=(
    '<div class="item-header">'+
      '<div class="item-intent" title="'+esc(item.intent)+'">'+esc(item.intent)+'</div>'+
      '<div class="item-meta">'+fb+lb+ob+'<span class="meta-time" data-ts="'+ts+'">'+timeAgo(ts)+'</span></div>'+
    '</div>'+
    '<div class="item-answer">'+
      '<div class="answer-label">Agent answer</div>'+
      '<textarea class="answer-textarea" placeholder="Paste agent answer here\u2026">'+esc(item.decision||'')+'</textarea>'+
    '</div>'+
    '<div class="item-error"></div>'+
    '<div class="item-actions">'+
      '<button class="btn btn-paste">&#x1F4CB; Paste</button>'+
      '<button class="btn btn-sync">&#x2705; Sync</button>'+
      '<button class="btn btn-discard">&#x1F5D1;</button>'+
    '</div>'
  );
  var ta=el.querySelector('.answer-textarea');
  var errEl=el.querySelector('.item-error');
  var pasteBtn=el.querySelector('.btn-paste');
  var syncBtn=el.querySelector('.btn-sync');
  var discardBtn=el.querySelector('.btn-discard');

  pasteBtn.addEventListener('click',function(){
    errEl.textContent='';errEl.classList.remove('visible');
    navigator.clipboard.readText().then(function(t){
      if(t){ta.value=t;ta.focus();}
    }).catch(function(){
      errEl.textContent='Warning: Clipboard not accessible';errEl.classList.add('visible');
    });
  });

  syncBtn.addEventListener('click',function(){
    errEl.textContent='';errEl.classList.remove('visible');
    var decision=ta.value.trim();
    if(!decision){errEl.textContent='Warning: Answer cannot be empty.';errEl.classList.add('visible');return;}
    el.classList.add('syncing');
    syncBtn.innerHTML='<span class="spinner"></span> Syncing\u2026';
    syncHistoryItem(item, decision, { activeFile:af||'', languageId:lang||'' }).then(function(r){
      if(!r.ok)throw new Error('HTTP '+r.status);
      return deleteQueueItem(item.id);
    }).then(function(){removeCard(item.id);fetchHist();})
    .catch(function(e){
      el.classList.remove('syncing');
      el.classList.add('has-error');
      syncBtn.innerHTML='Sync';
      errEl.textContent='Warning: '+e.message;
      errEl.classList.add('visible');
      setTimeout(function(){el.classList.remove('has-error');},4000);
    });
  });

  discardBtn.addEventListener('click',function(){
    deleteQueueItem(item.id).finally(function(){removeCard(item.id);});
  });

  return el;
}

function deleteQueueItem(id){
  return apiFetch('/api/queue/'+encodeURIComponent(id),{method:'DELETE'}).catch(function(){});
}

function removeCard(id){
  var e=itemMap[id];
  if(e&&e.el.parentNode)e.el.parentNode.removeChild(e.el);
  delete itemMap[id];
  queueItems=queueItems.filter(function(item){ return item.id!==id; });
  updateQueueVisibility();
}

function addCard(item){
  queueItems=[item].concat(queueItems.filter(function(existing){ return existing.id!==item.id; }));
  renderQueue(queueItems);
}

function renderQueue(items){
  queueItems=(items||[]).slice().sort(function(a,b){ return (b.timestamp_ms||b.timestamp||0)-(a.timestamp_ms||a.timestamp||0); });
  if(queueList)queueList.innerHTML='';itemMap={};
  queueItems.slice(0,1).forEach(function(item){
    var el=buildCard(item);if(queueList)queueList.appendChild(el);itemMap[item.id]={item:item,el:el};
  });
  updateQueueVisibility();
}

/* load queue from API */
function refreshQueue(){
  if(loadStatus)loadStatus.textContent='';
  apiFetch('/api/queue')
    .then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();})
    .then(function(d){renderQueue(Array.isArray(d)?d:[]);})
    .catch(function(e){if(loadStatus)loadStatus.textContent='Warning: queue: '+e.message;});
}

/* clear all */
var _clearAllBtn=document.getElementById('clear-all-btn');
if(_clearAllBtn)_clearAllBtn.addEventListener('click',function(){
  var ids=queueItems.map(function(item){ return item.id; });
  if(!ids.length)return;
  if(!confirm('Remove all '+ids.length+' pending item(s) without syncing?'))return;
  ids.forEach(function(id){deleteQueueItem(id).finally(function(){removeCard(id);});});
});

function send(){
  var t=inp?inp.value.trim():'';if(!t)return;
  if(inp)inp.value='';
  flashStatus('Translating to minimal English...',false,0);if(btn)btn.disabled=true;

  requestEditorContext().catch(function(){
    return { activeFile:'', languageId:'' };
  }).then(function(editorContext){
    var originLanguage=resolveOriginLanguage(t);
    var item={
      id:Date.now().toString(36)+Math.random().toString(36).slice(2,7),
      intent:t,
      project_path:WS_PATH,
      active_file:editorContext.activeFile||'',
      language_id:editorContext.languageId||'',
      origin_language:originLanguage,
      timestamp_ms:Date.now(),
      decision:'',
      source_ide:sourceIde(),
      tags:integrationTags(editorContext.languageId||'').concat(originLanguage&&originLanguage!=='english'?['origin_language:'+originLanguage]:[]),
      agent_model:null
    };

    return normalizePrompt(t).catch(function(e){
      flashStatus('Normalization skipped: '+e.message,true,5000);
      return t;
    }).then(function(normalized){
      return { item:item, normalized:normalized };
    });
  }).then(function(result){
      var item=result.item;
      var normalized=result.normalized;
      item.normalized=normalized||'';
      flashStatus(normalized !== t ? 'Translated and queueing…' : 'Queueing prompt…',false,0);
      return apiFetch('/api/queue',{
        method:'POST',
        headers:{'Content-Type':'application/json'},
        body:JSON.stringify(item)
      }).then(function(){
        addCard(item);
        saveToHistory(item, normalized);
        flashStatus(normalized !== t ? 'Translated and sent to IDE.' : 'Queued and sent to IDE.',false,4000);
        api.postMessage({type:'openChat',query:normalized});
      }).catch(function(e){
        addCard(item);
        saveToHistory(item, normalized);
        flashStatus('Queue backend unreachable: '+e.message,true,6000);
        api.postMessage({type:'openChat',query:normalized});
      });
  }).finally(function(){if(btn)btn.disabled=false;});
}

if(btn)btn.addEventListener('click',send);
if(inp)inp.addEventListener('keydown',function(e){
  if((e.ctrlKey||e.metaKey)&&e.key==='Enter'){e.preventDefault();send();}
});

/* save to chat history */
function saveToHistory(item, normalized){
  var entry={
    id:item.id,
    intent:item.intent,
    normalized:normalized||item.intent,
    project_path:item.project_path||'',
    timestamp_ms:item.timestamp_ms||Date.now(),
    active_file:item.active_file||'',
    language_id:item.language_id||'',
    origin_language:item.origin_language||'',
    decision:item.decision||'',
    source_ide:item.source_ide||sourceIde(),
    tags:uniqueStrings(item.tags||[]),
    agent_model:item.agent_model||null
  };
  apiFetch('/api/chat/history',{
    method:'POST',
    headers:{'Content-Type':'application/json'},
    body:JSON.stringify(entry)
  }).catch(function(){/* ignore */});
}

/* history tab */
var histPendingList=document.getElementById('hist-pending-list');
var histSyncedList=document.getElementById('hist-synced-list');
var histEmpty=document.getElementById('hist-empty');
var histLoadStatus=document.getElementById('hist-load-status');
var histProjectLabel=document.getElementById('hist-project-label');
if(histProjectLabel&&WS_PATH){
  var pbase=WS_PATH.replace(/\\\\/g,'/').split('/').pop();
  histProjectLabel.textContent=pbase?'Project: '+pbase:WS_PATH;
}

function fetchHist(){
  if(histLoadStatus)histLoadStatus.textContent='';
  if(histPendingList)histPendingList.innerHTML='';
  if(histSyncedList)histSyncedList.innerHTML='';
  if(!WS_PATH){
    if(histEmpty){
      histEmpty.textContent='Open a project folder to view its chat history.';
      histEmpty.style.display='block';
    }
    return;
  }
  if(histEmpty)histEmpty.style.display='none';
  var url='/api/chat/history?project='+encodeURIComponent(WS_PATH);
  Promise.all([
    apiFetch(url).then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();}),
    apiFetch('/api/queue').then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();}).catch(function(){ return []; })
  ])
    .then(function(all){
      var items=all[0];
      var queue=(Array.isArray(all[1])?all[1]:[]).filter(function(item){
        return !WS_PATH || !item.project_path || item.project_path===WS_PATH;
      });
      var pendingMap={};
      queue.forEach(function(item){ pendingMap[item.id]=true; });
      if(!items||!items.length){if(histEmpty)histEmpty.style.display='block';return;}
      items.forEach(function(it){
        var target=(pendingMap[it.id]||!it.memory_entry_id)?histPendingList:histSyncedList;
        if(target)target.appendChild(buildHistCard(it,pendingMap));
      });
    })
    .catch(function(e){if(histLoadStatus)histLoadStatus.textContent='Warning: '+e.message;});
}

function buildHistCard(it,pendingMap){
  var el=document.createElement('div');
  var isPending=!!(pendingMap&&pendingMap[it.id]);
  var isSynced=!!it.memory_entry_id;
  el.className='hist-item'+(isPending?' pending':(isSynced?' synced':''));
  var ts=it.timestamp_ms||0;
  var diff=it.normalized&&it.normalized!==it.intent;
  var decision=(it.decision||'').trim();
  var originLang=(it.origin_language||'').trim();
  el.innerHTML=(
    '<div class="hist-top">'+
      '<div class="hist-intent">'+esc(it.intent)+'</div>'+
      (isPending?'<span class="badge-pending">&#x23F3; Pending Answer</span>':(isSynced?'<span class="badge-synced">&#x2713; Synced</span>':''))+
    '</div>'+
    (originLang?'<div class="hist-normalized">Language: '+esc(originLang)+'</div>':'')+
    (diff?'<div class="hist-normalized">→ '+esc(it.normalized)+'</div>':'')+
    (decision?'<div class="hist-normalized">'+esc(decision)+'</div>':'')+
    '<div class="hist-row">'+
      '<span class="hist-time" data-hts="'+ts+'">'+timeAgo(ts)+'</span>'+
      '<button class="hist-del" title="Delete">🗑</button>'+
    '</div>'
  );
  el.querySelector('.hist-del').addEventListener('click',function(e){
    e.stopPropagation();
    apiFetch('/api/chat/history/'+encodeURIComponent(it.id),{method:'DELETE'})
      .finally(function(){fetchHist();});
  });
  el.addEventListener('click',function(e){
    if(e.target.classList.contains('hist-del'))return;
    document.querySelectorAll('.tab-btn').forEach(function(x){x.classList.toggle('active',x.getAttribute('data-tab')==='chat');});
    document.querySelectorAll('.tab-panel').forEach(function(p){p.classList.toggle('active',p.id==='chat-tab');});
    if(inp){inp.value=it.intent;inp.focus();}
  });
  return el;
}

var _histRefreshBtn=document.getElementById('hist-refresh-btn');
if(_histRefreshBtn)_histRefreshBtn.addEventListener('click',fetchHist);

/* settings */
function setVal(id,v){var el=document.getElementById(id);if(el&&v!=null)el.value=String(v);}

function populateIdeFields(s){
  setVal('s-normalize',  s.normalizeMode||'auto');
  setVal('s-norm-timeout',s.normalizeTimeout||30);
  setVal('s-chunk-limit', s.chunkCharLimit||800);
  setVal('s-origin-language', s.originLanguage||'auto');
  setVal('s-norm-prompt', s.normalizePrompt||DEFAULT_NORMALIZE_PROMPT);
  setVal('s-answer-translate', s.translateAnswer===false?'false':'true');
  setVal('s-answer-prompt', s.answerTranslatePrompt||DEFAULT_ANSWER_TRANSLATE_PROMPT);
  setVal('s-think-mode', s.thinkMode===true?'true':'false');
  setVal('s-benchmark-text', s.benchmarkText||'');
  IDE_SETTINGS.benchmarkModels=Array.isArray(s.benchmarkModels)?s.benchmarkModels.slice():IDE_SETTINGS.benchmarkModels;
  renderBenchmarkModels();
}

function fetchSettings(){
  var n=document.getElementById('settings-notice');
  if(n)n.textContent='';
  populateIdeFields(IDE_SETTINGS);
  apiFetch('/api/inference/settings')
    .then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();})
    .then(function(s){
      setVal('s-provider',s.provider);setVal('s-url',s.url);
      setVal('s-apikey',s.api_key);
      // update apikey hint based on provider
      var keyHint=document.getElementById('s-apikey-hint');
      var def=PROVIDER_DEFAULTS[s.provider]||PROVIDER_DEFAULTS.custom;
      if(keyHint)keyHint.textContent=def.requireKey?'Required for this provider.':'Leave blank for local providers.';
      // fetch models then select current model
      fetchModels(s.model);
    })
    .catch(function(e){
      if(n)n.textContent='Warning: could not load inference settings: '+e.message;
      fetchModels(null);
    });
}

var _saveSettingsBtn=document.getElementById('save-settings-btn');
if(_saveSettingsBtn)_saveSettingsBtn.addEventListener('click',function(){
  var gv=function(id){var e=document.getElementById(id);return e?e.value:'';};
  syncBenchmarkModelsFromDom();
  var inferencePayload={
    provider:gv('s-provider'),
    url:gv('s-url').trim(),
    api_key:gv('s-apikey'),
    model:getModelValue()
  };
  var idePayload={
    normalizeMode:gv('s-normalize'),
    normalizeTimeout:parseInt(gv('s-norm-timeout'),10)||30,
    chunkCharLimit:parseInt(gv('s-chunk-limit'),10)||800,
    originLanguage:gv('s-origin-language')||'auto',
    normalizePrompt:gv('s-norm-prompt').trim()||DEFAULT_NORMALIZE_PROMPT,
    translateAnswer:gv('s-answer-translate')==='true',
    answerTranslatePrompt:gv('s-answer-prompt').trim()||DEFAULT_ANSWER_TRANSLATE_PROMPT,
    thinkMode:gv('s-think-mode')==='true',
    benchmarkText:gv('s-benchmark-text').trim(),
    benchmarkModels:IDE_SETTINGS.benchmarkModels
  };
  Object.assign(IDE_SETTINGS,idePayload);
  var n=document.getElementById('settings-notice');
  if(n)n.textContent='Saving\u2026';
  api.postMessage({type:'saveIdeSettings',settings:idePayload});
  apiFetch('/api/inference/settings',{
    method:'POST',
    headers:{'Content-Type':'application/json'},
    body:JSON.stringify(inferencePayload)
  }).then(function(r){
    if(!r.ok)throw new Error('HTTP '+r.status);
    if(n)n.textContent='Saved.';
    setTimeout(function(){if(n)n.textContent='';},2500);
  }).catch(function(e){if(n)n.textContent='IDE settings saved. Warning (inference backend): '+e.message;});
});

var _benchmarkModelList=document.getElementById('benchmark-model-list');
if(_benchmarkModelList)_benchmarkModelList.addEventListener('click',function(e){
  var idx=e.target&&e.target.getAttribute?e.target.getAttribute('data-bench-remove'):null;
  if(idx==null)return;
  e.preventDefault();
  syncBenchmarkModelsFromDom();
  IDE_SETTINGS.benchmarkModels=IDE_SETTINGS.benchmarkModels.filter(function(_,i){ return String(i)!==String(idx); });
  renderBenchmarkModels();
});

if(_benchmarkModelList)_benchmarkModelList.addEventListener('input',function(){
  syncBenchmarkModelsFromDom();
});

var _addBenchmarkModelBtn=document.getElementById('add-benchmark-model-btn');
if(_addBenchmarkModelBtn)_addBenchmarkModelBtn.addEventListener('click',function(){
  syncBenchmarkModelsFromDom();
  IDE_SETTINGS.benchmarkModels=(IDE_SETTINGS.benchmarkModels||[]).concat(['']);
  renderBenchmarkModels();
});

var _runBenchmarkBtn=document.getElementById('run-benchmark-btn');
if(_runBenchmarkBtn)_runBenchmarkBtn.addEventListener('click',runBenchmark);

/* Auto Tune button — probe model context window and fill chunk size */
var _autoTuneBtn=document.getElementById('auto-tune-btn');
if(_autoTuneBtn)_autoTuneBtn.addEventListener('click',function(){
  var notice=document.getElementById('auto-tune-notice');
  if(notice){notice.textContent='Probing model…';notice.className='settings-hint';}
  _autoTuneBtn.disabled=true;
  apiFetch('/api/inference/probe',{
    method:'POST',
    headers:{'Content-Type':'application/json'},
    body:JSON.stringify({
      model:getModelValue()||undefined,
      url:((document.getElementById('s-url')||{}).value||'').trim()||undefined,
      provider:((document.getElementById('s-provider')||{}).value||'').trim()||undefined
    })
  })
    .then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();})
    .then(function(d){
      var chunkEl=document.getElementById('s-chunk-limit');
      if(chunkEl)chunkEl.value=String(d.suggested_chunk_chars||800);
      var timeoutEl=document.getElementById('s-norm-timeout');
      if(timeoutEl){
        var suggestedTimeout=Math.max(30,Math.round((d.context_length||8192)/1000)*5);
        timeoutEl.value=String(Math.min(suggestedTimeout,120));
      }
      var msg=d.note||(d.model+' • ctx '+d.context_length+' tokens → chunk '+d.suggested_chunk_chars+' chars');
      if(notice){notice.textContent=msg;notice.className='settings-hint';}
    })
    .catch(function(e){
      if(notice){notice.textContent='Probe failed: '+e.message+'. Using defaults.';notice.className='hint-error';}
    })
    .finally(function(){
      _autoTuneBtn.disabled=false;
    });
});

/* provider change — auto-fill URL + fetch model list */
var _providerSel=document.getElementById('s-provider');
if(_providerSel)_providerSel.addEventListener('change',function(){onProviderChange(false);});

/* model select change — show/hide custom input */
var _modelSel=document.getElementById('s-model-select');
if(_modelSel)_modelSel.addEventListener('change',function(){
  var inp=document.getElementById('s-model-custom');
  if(inp)inp.style.display=(this.value==='__custom__')?'':'none';
});

/* model refresh button */
var _modelRefreshBtn=document.getElementById('s-model-refresh-btn');
if(_modelRefreshBtn)_modelRefreshBtn.addEventListener('click',function(){fetchModels(getModelValue());});

/* extension -> webview messages */
window.addEventListener('message',function(ev){
  var m=ev.data;
  if(m.type==='apiResponse'){
    var pending=pendingApi[m.requestId];
    if(!pending)return;
    delete pendingApi[m.requestId];
    clearTimeout(pending.timer);
    if(m.error){
      pending.reject(new Error(m.error));
      return;
    }
    pending.resolve({
      ok:!!m.ok,
      status:typeof m.status==='number'?m.status:0,
      text:function(){ return Promise.resolve(m.bodyText||''); },
      json:function(){
        return Promise.resolve().then(function(){
          return m.bodyText ? JSON.parse(m.bodyText) : null;
        });
      }
    });
  } else if(m.type==='info'){
    flashStatus(m.text,false,4000);
  } else if(m.type==='ideSettingsSaved'){
    var n=document.getElementById('settings-notice');
    if(n&&n.textContent==='Saving\u2026')n.textContent='IDE settings saved.';
  } else if(m.type==='editorContextResponse'){
    var pending=pendingHost[m.requestId];
    if(!pending)return;
    delete pendingHost[m.requestId];
    clearTimeout(pending.timer);
    pending.resolve(m.context||{activeFile:'',languageId:''});
  } else if(m.type==='clipboardChanged'){
    var nextText=String(m.text||'');
    if(nextText && nextText!==lastClipboardText){
      lastClipboardText=nextText;
      maybeAutoSyncClipboard(nextText);
    }
  }
});

/* timestamp refresh */
setInterval(function(){
  document.querySelectorAll('.meta-time').forEach(function(el){
    var ts=parseInt(el.getAttribute('data-ts'),10);
    if(!isNaN(ts))el.textContent=timeAgo(ts);
  });
  document.querySelectorAll('.hist-time').forEach(function(el){
    var ts=parseInt(el.getAttribute('data-hts'),10);
    if(!isNaN(ts))el.textContent=timeAgo(ts);
  });
},60000);

/* init */
updateQueueVisibility();
refreshQueue();
flashStatus('',false,0);
if(inp)inp.focus();
}catch(e){
var eb=document.getElementById('_dbg');
if(eb){eb.style.display='block';eb.textContent='Cortex Chat init error: '+e.message+'\\n'+e.stack;}
console.error('[cortex-chat-webview] INIT CRASH',e);
}
}());`;

        return (
            '<!DOCTYPE html>\n<html lang="en">\n<head>\n' +
            '<meta charset="UTF-8">\n' +
          '<meta http-equiv="Content-Security-Policy" content="default-src * \'unsafe-inline\' \'unsafe-eval\' data: blob:; script-src \'nonce-' + nonce + '\' \'unsafe-eval\'; connect-src * \'unsafe-inline\' \'unsafe-eval\' data: blob:;">\n' +
            '<style>\n' + CSS + '\n</style>\n' +
            '</head>\n<body>\n' +
            '<div id="_dbg" style="display:none;position:fixed;top:0;left:0;right:0;z-index:9999;' +
            'background:#b00020;color:#fff;padding:8px;font-family:monospace;font-size:11px;' +
            'white-space:pre-wrap;overflow:auto;max-height:180px"></div>\n' +
            BODY + '\n' +
          '<script nonce="' + nonce + '">\n' + JS + '\n</script>\n' +
            '</body>\n</html>'
        );
    }
}

// ── Clipboard monitor (extension host scope) ─────────────────────────────────
function startClipboardMonitor(provider) {
  if (!vscode || !vscode.env || typeof vscode.env.clipboard?.readText !== 'function') {
    return { dispose() {} };
  }

  let seeded = false;
  let lastText = '';
  let polling = false;

  const timer = setInterval(async () => {
    if (polling) {
      return;
    }
    polling = true;
    try {
      const text = await vscode.env.clipboard.readText();
      if (!seeded) {
        seeded = true;
        lastText = text || '';
        return;
      }
      if (!text || text === lastText) {
        return;
      }
      lastText = text;
      provider._post({ type: 'clipboardChanged', text });
    } catch (_) {
    } finally {
      polling = false;
    }
  }, CLIPBOARD_POLL_MS);

  return {
    dispose() {
      clearInterval(timer);
    },
  };
}

// ── Extension lifecycle ────────────────────────────────────────────────────────
function activate(context) {
  if (!vscode) {
    throw new Error('VS Code API unavailable');
  }
    void removeLegacySyncExtension(context);
    const provider = new CortexChatViewProvider(context);
    context.subscriptions.push(
        vscode.window.registerWebviewViewProvider('cortex.chatView', provider, {
            webviewOptions: { retainContextWhenHidden: true }
        })
    );

    context.subscriptions.push(
        vscode.commands.registerCommand('cortex.chat', () => {
            vscode.commands.executeCommand('workbench.view.extension.cortex-panel')
                .then(() => provider.focus(), () => provider.focus());
        })
    );

    const statusBar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 500);
    statusBar.command = 'cortex.chat';
    statusBar.text = '$(zap) Cortex';
    statusBar.tooltip = 'Open Cortex Chat panel';
    statusBar.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground');
    statusBar.show();
    context.subscriptions.push(statusBar);
    context.subscriptions.push(startClipboardMonitor(provider));
}

function deactivate() {}

module.exports = {
  activate,
  deactivate,
  CortexChatViewProvider,
  DEFAULT_IDE_SETTINGS,
  IDE_PRESETS,
  detectIdeKey,
};

