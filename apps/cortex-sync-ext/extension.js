/**
 * cortex-sync Bridge — VS Code Extension  v0.4.1-alpha
 *
 * Captures complete AI chat sessions from three source formats and posts them
 * as single grouped entries to the cortex-sync daemon at
 * http://127.0.0.1:47474/api/remember.
 *
 * Source 1 — VS Code / Windsurf / Trae workspaceStorage chatSessions JSONL
 *   ~/Library/Application Support/{Code,Windsurf,Trae}/User/workspaceStorage/
 *             <hash>/chatSessions/<session>.jsonl   (Copilot delta-log format)
 *
 * Source 2 — Cursor globalStorage cursorDiskKV SQLite table
 *   ~/Library/Application Support/Cursor/User/globalStorage/state.vscdb
 *   Rows: composerData:<id>  +  bubbleId:<composerId>:<bubbleId>
 *   type=1 = user message,  type=2 = AI response
 *
 * Source 3 — Antigravity brain directory (Google's Go-based AI IDE)
 *   ~/.gemini/antigravity/brain/<session-uuid>/
 *             task.md.metadata.json               → intent (summary)
 *             implementation_plan.md.metadata.json → decision (summary)
 *             walkthrough.md.metadata.json          → decision fallback
 *
 * One timeline entry per chat session.  MD5 hash deduplication.
 * 10 s silence debounce on JSONL changes.  30 s poll interval for Cursor SQLite.
 */

'use strict';

const vscode = require('vscode');
const http = require('http');
const fs = require('fs');
const path = require('path');
const os = require('os');
const crypto = require('crypto');

// ─────────────────────────────────────────────────────────────────────────────
// Constants
// ─────────────────────────────────────────────────────────────────────────────

const DAEMON_URL = 'http://127.0.0.1:47474/api/remember';
const REQUEST_TIMEOUT_MS = 5000;
const DEBOUNCE_MS = 10_000;
const CURSOR_POLL_MS = 30_000;

const STATE_PATH = path.join(
    os.homedir(), '.cortexast', 'state', 'sync_ext_state.json'
);

// ─────────────────────────────────────────────────────────────────────────────
// In-memory state
// ─────────────────────────────────────────────────────────────────────────────

let committedHashes = {};
const pendingTimers = new Map();
let cursorPollTimer = null;

// ─────────────────────────────────────────────────────────────────────────────
// Persistent state helpers
// ─────────────────────────────────────────────────────────────────────────────

function loadState() {
    try {
        committedHashes = JSON.parse(fs.readFileSync(STATE_PATH, 'utf8')) || {};
    } catch {
        committedHashes = {};
    }
}

function saveState() {
    try {
        fs.mkdirSync(path.dirname(STATE_PATH), { recursive: true });
        fs.writeFileSync(STATE_PATH, JSON.stringify(committedHashes, null, 2), 'utf8');
    } catch { /* best-effort */ }
}

// ─────────────────────────────────────────────────────────────────────────────
// OS / Platform detection
//
// All IDE storage paths differ by OS. The logic below mirrors the Rust
// crate at crates/cortex-sync/src/platform.rs — keep both in sync when
// adding new IDEs or platforms.
//
// | Platform | App-support base              | Notes                        |
// |----------|-------------------------------|------------------------------|
// | macOS    | ~/Library/Application Support | Default for all GUI IDEs      |
// | Linux    | $XDG_CONFIG_HOME or ~/.config | XDG Base Dir spec            |
// | Windows  | %APPDATA%                     | ~\AppData\Roaming fallback   |
//
// Per-IDE workspaceStorage paths:
// | IDE       | macOS                                         | Linux                             | Windows                    |
// |-----------|-----------------------------------------------|-----------------------------------|----------------------------|
// | VS Code   | ~/Library/Application Support/Code/...        | ~/.config/Code/...                | %APPDATA%\Code\...         |
// | Windsurf  | ~/Library/Application Support/windsurf/...    | ~/.config/windsurf/...            | %APPDATA%\Windsurf\...     |
// | Trae      | ~/Library/Application Support/Trae/...         | ~/.config/Trae/...                | %APPDATA%\Trae\...         |
//
// Cursor uses SQLite globalStorage (NOT chatSessions JSONL) — all platforms
// follow the same layout under <app-support-base>/Cursor/User/globalStorage/.
//
// Antigravity stores in ~/.gemini/antigravity/brain/ on ALL platforms.
// ─────────────────────────────────────────────────────────────────────────────

function detectIde() {
    const appName = vscode.env.appName.toLowerCase();
    if (appName.includes('cursor'))      return 'cursor';
    if (appName.includes('windsurf'))    return 'windsurf';
    if (appName.includes('trae'))        return 'trae';
    if (appName.includes('antigravity')) return 'antigravity';
    if (appName.includes('claude'))      return 'claudecode';
    return 'vscode';
}

function activeWorkspacePath() {
    return vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || os.homedir();
}

/**
 * Returns the OS-specific "application support" base directory.
 *   macOS   → ~/Library/Application Support
 *   Linux   → $XDG_CONFIG_HOME (if absolute) else ~/.config
 *   Windows → %APPDATA% else ~/AppData/Roaming
 */
function appSupportBase() {
    if (process.platform === 'darwin') {
        return path.join(os.homedir(), 'Library', 'Application Support');
    }
    if (process.platform === 'linux') {
        const xdg = process.env.XDG_CONFIG_HOME;
        if (xdg && path.isAbsolute(xdg)) return xdg;
        return path.join(os.homedir(), '.config');
    }
    // Windows
    return process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming');
}

/**
 * Returns the app directory name for a given IDE under appSupportBase().
 * Windsurf uses lowercase on macOS/Linux and title-case on Windows
 * (matching the installer's casing).
 */
function ideAppDirName(ide) {
    switch (ide) {
        case 'vscode':    return 'Code';
        case 'cursor':    return 'Cursor';
        case 'windsurf':  return process.platform === 'win32' ? 'Windsurf' : 'windsurf';
        case 'trae':      return 'Trae';
        default:          return ide;
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Hash deduplication
// ─────────────────────────────────────────────────────────────────────────────

function computeHash(intent, decision) {
    return crypto
        .createHash('md5')
        .update(intent.trim() + '\0' + decision.trim())
        .digest('hex');
}

function isNewOrUpdated(stateKey, intent, decision) {
    const hash = computeHash(intent, decision);
    if (committedHashes[stateKey] === hash) return null;
    return hash;
}

function commitAndPost(stateKey, hash, payload) {
    committedHashes[stateKey] = hash;
    saveState();
    postToDaemon(payload);
}

// ─────────────────────────────────────────────────────────────────────────────
// HTTP post to cortex-sync daemon
// ─────────────────────────────────────────────────────────────────────────────

function postToDaemon(payload) {
    const data = JSON.stringify(payload);
    const req = http.request(DAEMON_URL, {
        method: 'POST',
        timeout: REQUEST_TIMEOUT_MS,
        headers: {
            'Content-Type': 'application/json',
            'Content-Length': Buffer.byteLength(data),
        },
    }, res => { res.resume(); });
    req.on('timeout', () => req.destroy());
    req.on('error', () => { /* daemon not running — silently skip */ });
    req.write(data);
    req.end();
}

// ═════════════════════════════════════════════════════════════════════════════
// SOURCE 1 — workspaceStorage chatSessions JSONL  (VS Code, Windsurf, Trae)
// ═════════════════════════════════════════════════════════════════════════════

function workspaceStorageRoots() {
    const base = appSupportBase();
    // NOTE: Cursor does NOT store chatSessions JSONL — handled by Source 2.
    // NOTE: Antigravity stores in brain dir — handled by Source 3.
    return [
        { ide: 'vscode',   app: ideAppDirName('vscode') },
        { ide: 'windsurf', app: ideAppDirName('windsurf') },
        { ide: 'trae',     app: ideAppDirName('trae') },
    ]
        .map(({ ide, app }) => ({
            ide,
            root: path.join(base, app, 'User', 'workspaceStorage'),
        }))
        .filter(({ root }) => {
            try { return fs.existsSync(root); } catch { return false; }
        });
}

function decodeFileUri(uri) {
    try {
        const decoded = decodeURIComponent(uri);
        const stripped = decoded.replace(/^file:\/\//, '');
        return process.platform !== 'win32'
            ? stripped.replace(/^\/{2,}/, '/')
            : stripped;
    } catch { return ''; }
}

function readWorkspaceProjectPath(storageDir) {
    try {
        const v = JSON.parse(fs.readFileSync(path.join(storageDir, 'workspace.json'), 'utf8'));
        if (v.folder) return decodeFileUri(v.folder);
        if (v.workspace) return path.dirname(decodeFileUri(v.workspace));
    } catch { /* fall through */ }
    try {
        const v = JSON.parse(fs.readFileSync(path.join(storageDir, 'meta.json'), 'utf8'));
        if (v.name) return v.name;
    } catch { /* fall through */ }
    return '';
}

function extractFromRequests(requests, intentParts, decisionParts) {
    for (const req of requests) {
        const msgText = req?.message?.text;
        if (msgText && typeof msgText === 'string' && msgText.trim())
            intentParts.push(msgText.trim());
        const response = req?.response;
        if (Array.isArray(response)) {
            for (const part of response) {
                if ((part.kind === undefined || part.kind === null) &&
                    typeof part.value === 'string' && part.value.trim())
                    decisionParts.push(part.value.trim());
            }
        }
    }
}

function parseChatSessionJsonl(filePath) {
    let raw;
    try { raw = fs.readFileSync(filePath, 'utf8'); } catch { return null; }
    let sessionId = path.basename(filePath, '.jsonl');
    let customTitle = '';
    const intentParts = [], decisionParts = [];
    for (const rawLine of raw.split('\n')) {
        const line = rawLine.trim();
        if (!line) continue;
        let obj; try { obj = JSON.parse(line); } catch { continue; }
        const kind = obj.kind;
        if (kind === 0) {
            const v = obj.v; if (!v) continue;
            if (v.sessionId) sessionId = v.sessionId;
            if (v.customTitle) customTitle = v.customTitle;
            if (Array.isArray(v.requests)) extractFromRequests(v.requests, intentParts, decisionParts);
        } else if (kind === 1) {
            const k = obj.k, v = obj.v;
            if (Array.isArray(k)) {
                if (k[0] === 'customTitle' && typeof v === 'string' && v) customTitle = v;
                if (k[0] === 'sessionId'   && typeof v === 'string' && v) sessionId   = v;
            }
        } else if (kind === 2) {
            const k = obj.k, v = obj.v;
            if (Array.isArray(k) && k[0] === 'requests' && Array.isArray(v))
                extractFromRequests(v, intentParts, decisionParts);
        }
    }
    const intentRaw  = intentParts.join('\n\n').trim();
    const decisionRaw = decisionParts.join('\n\n').trim();
    if (!intentRaw && !decisionRaw) return null;
    return { sessionId, intent: customTitle || intentRaw || decisionRaw.slice(0, 120), decision: decisionRaw };
}

function processJsonlSessionFile(filePath, ide, projectPath) {
    const parsed = parseChatSessionJsonl(filePath);
    if (!parsed) return;
    const { sessionId, intent, decision } = parsed;
    const stateKey = `${ide}:${sessionId}`;
    const hash = isNewOrUpdated(stateKey, intent, decision);
    if (!hash) return;
    commitAndPost(stateKey, hash, {
        source_ide: ide,
        intent,
        decision,
        project_path: projectPath || activeWorkspacePath(),
        tags: ['chat_session', ide],
    });
}

function scheduleProcess(filePath, ide, projectPath) {
    const existing = pendingTimers.get(filePath);
    if (existing) clearTimeout(existing);
    const timer = setTimeout(() => {
        pendingTimers.delete(filePath);
        processJsonlSessionFile(filePath, ide, projectPath);
    }, DEBOUNCE_MS);
    pendingTimers.set(filePath, timer);
}

function bootstrapJsonlSessions() {
    for (const { ide, root } of workspaceStorageRoots()) {
        let storageDirs;
        try {
            storageDirs = fs
                .readdirSync(root, { withFileTypes: true })
                .filter(d => d.isDirectory())
                .map(d => path.join(root, d.name));
        } catch { continue; }

        for (const storageDir of storageDirs) {
            const chatDir = path.join(storageDir, 'chatSessions');
            if (!fs.existsSync(chatDir)) continue;
            const projectPath = readWorkspaceProjectPath(storageDir);
            let files;
            try { files = fs.readdirSync(chatDir); } catch { continue; }
            for (const f of files) {
                if (!f.endsWith('.jsonl')) continue;
                processJsonlSessionFile(path.join(chatDir, f), ide, projectPath);
            }
        }
    }
}

function registerJsonlWatchers(context) {
    for (const { ide, root } of workspaceStorageRoots()) {
        try {
            const pattern = new vscode.RelativePattern(
                vscode.Uri.file(root),
                '**/chatSessions/*.jsonl'
            );
            const watcher = vscode.workspace.createFileSystemWatcher(pattern);
            const onChanged = (uri) => {
                const filePath = uri.fsPath;
                const rel = path.relative(root, filePath);
                const parts = rel.split(path.sep);
                const storageDir = parts.length >= 3 ? path.join(root, parts[0]) : '';
                const projectPath = storageDir
                    ? readWorkspaceProjectPath(storageDir)
                    : activeWorkspacePath();
                scheduleProcess(filePath, ide, projectPath || activeWorkspacePath());
            };
            watcher.onDidCreate(onChanged);
            watcher.onDidChange(onChanged);
            context.subscriptions.push(watcher);
        } catch { /* IDE storage root not accessible */ }
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// SOURCE 2 — Cursor globalStorage SQLite  (cursorDiskKV)
// ═════════════════════════════════════════════════════════════════════════════

function cursorDbPath() {
    return path.join(
        appSupportBase(), ideAppDirName('cursor'), 'User', 'globalStorage', 'state.vscdb'
    );
}

/**
 * Run a read-only SQLite query via the sqlite3 CLI.
 * Returns parsed JSON array of row objects, or [] on failure.
 * Safe against injection because sql is always a hard-coded string literal.
 */
function sqliteQuery(dbPath, sql) {
    if (!fs.existsSync(dbPath)) return [];

    // Method 1: node:sqlite (Node.js >= 22.5, available in Electron 30+)
    try {
        const { DatabaseSync } = require('node:sqlite');
        const db = new DatabaseSync(dbPath, { open: false });
        db.open();
        const stmt = db.prepare(sql);
        const rows = stmt.all();
        db.close();
        return rows;
    } catch { /* fall through to CLI */ }

    // Method 2: sqlite3 CLI fallback
    try {
        const { execFileSync } = require('child_process');
        const out = execFileSync('sqlite3', [dbPath, '-json', sql], {
            timeout: 8000,
            maxBuffer: 64 * 1024 * 1024,
        });
        return JSON.parse(out.toString() || '[]');
    } catch { return []; }
}

function processCursorSessions() {
    const dbPath = cursorDbPath();
    const rows = sqliteQuery(
        dbPath,
        "SELECT key, value FROM cursorDiskKV WHERE key LIKE 'composerData:%' OR key LIKE 'bubbleId:%'"
    );
    if (!rows.length) return;

    // Split into composers and bubbles
    const composerIds = new Set();
    /** @type {Map<string, Array<{type:number, text:string, createdAt:string}>>} */
    const bubblesByComposer = new Map();

    for (const row of rows) {
        const key = row.key;
        if (key.startsWith('composerData:')) {
            composerIds.add(key.slice('composerData:'.length));
        } else if (key.startsWith('bubbleId:')) {
            // bubbleId:<composerId>:<bubbleId>
            const rest = key.slice('bubbleId:'.length);
            const colon = rest.indexOf(':');
            if (colon < 0) continue;
            const composerId = rest.slice(0, colon);
            try {
                const d = typeof row.value === 'string'
                    ? JSON.parse(row.value)
                    : row.value;
                if (!bubblesByComposer.has(composerId))
                    bubblesByComposer.set(composerId, []);
                bubblesByComposer.get(composerId).push({
                    type: d.type,
                    text: d.text || '',
                    createdAt: d.createdAt || '',
                });
            } catch { /* corrupt row */ }
        }
    }

    const wsPath = activeWorkspacePath();

    for (const composerId of composerIds) {
        const bubbles = (bubblesByComposer.get(composerId) || [])
            .sort((a, b) => (a.createdAt < b.createdAt ? -1 : a.createdAt > b.createdAt ? 1 : 0));

        const userMsgs = bubbles
            .filter(b => b.type === 1 && b.text.trim())
            .map(b => b.text.trim());
        const aiMsgs = bubbles
            .filter(b => b.type === 2 && b.text.trim())
            .map(b => b.text.trim());

        if (!userMsgs.length && !aiMsgs.length) continue;

        const intent   = userMsgs.join('\n\n');
        const decision = aiMsgs.join('\n\n');
        const stateKey = `cursor:${composerId}`;
        const hash = isNewOrUpdated(stateKey, intent, decision);
        if (!hash) continue;

        commitAndPost(stateKey, hash, {
            source_ide: 'cursor',
            intent: intent || decision.slice(0, 120),
            decision,
            project_path: wsPath,
            tags: ['chat_session', 'cursor'],
        });
    }
}

// ═════════════════════════════════════════════════════════════════════════════
// SOURCE 3 — Antigravity brain  (~/.gemini/antigravity/brain/)
// ═════════════════════════════════════════════════════════════════════════════

function antigravityBrainDir() {
    return path.join(os.homedir(), '.gemini', 'antigravity', 'brain');
}

function readMetadataSummary(filePath) {
    try {
        const m = JSON.parse(fs.readFileSync(filePath, 'utf8'));
        return m.summary || '';
    } catch { return ''; }
}

/**
 * Derive project path from task.md — look for the first `file:///...` URI.
 */
function antigravityProjectPath(sessionDir) {
    try {
        const content = fs.readFileSync(path.join(sessionDir, 'task.md'), 'utf8');
        const m = content.match(/file:\/\/\/([^\s"')\]]+)/);
        if (m) {
            const parts = ('/' + m[1]).split('/').filter(Boolean);
            // Walk upward until we find a known project root marker
            for (let len = parts.length; len >= 2; len--) {
                const candidate = '/' + parts.slice(0, len).join('/');
                if (
                    fs.existsSync(path.join(candidate, '.git')) ||
                    fs.existsSync(path.join(candidate, 'Cargo.toml')) ||
                    fs.existsSync(path.join(candidate, 'package.json')) ||
                    fs.existsSync(path.join(candidate, 'go.mod'))
                ) {
                    return candidate;
                }
            }
            // Fallback: 3-level path from URI
            return '/' + parts.slice(0, 5).join('/');
        }
    } catch { /* no task.md */ }
    return '';
}

function processAntigravitySession(sessionDir, sessionId) {
    const intent = readMetadataSummary(path.join(sessionDir, 'task.md.metadata.json'));
    let decision = readMetadataSummary(path.join(sessionDir, 'implementation_plan.md.metadata.json'));
    if (!decision)
        decision = readMetadataSummary(path.join(sessionDir, 'walkthrough.md.metadata.json'));

    if (!intent && !decision) return;

    const projectPath = antigravityProjectPath(sessionDir) || activeWorkspacePath();
    const stateKey = `antigravity:${sessionId}`;
    const hash = isNewOrUpdated(stateKey, intent, decision);
    if (!hash) return;

    commitAndPost(stateKey, hash, {
        source_ide: 'antigravity',
        intent: intent || decision.slice(0, 120),
        decision,
        project_path: projectPath,
        tags: ['chat_session', 'antigravity'],
    });
}

function bootstrapAntigravitySessions() {
    const brainDir = antigravityBrainDir();
    if (!fs.existsSync(brainDir)) return;
    try {
        for (const sessionId of fs.readdirSync(brainDir)) {
            const sessionDir = path.join(brainDir, sessionId);
            try {
                if (!fs.statSync(sessionDir).isDirectory()) continue;
            } catch { continue; }
            processAntigravitySession(sessionDir, sessionId);
        }
    } catch { /* brain dir unreadable */ }
}

function registerAntigravityWatcher(context) {
    const brainDir = antigravityBrainDir();
    if (!fs.existsSync(brainDir)) return;
    try {
        const pattern = new vscode.RelativePattern(
            vscode.Uri.file(brainDir),
            '**/*.metadata.json'
        );
        const watcher = vscode.workspace.createFileSystemWatcher(pattern);
        const onChanged = (uri) => {
            const filePath = uri.fsPath;
            // filePath = <brainDir>/<sessionId>/<file>.metadata.json
            const rel = path.relative(brainDir, filePath);
            const parts = rel.split(path.sep);
            if (parts.length < 2) return;
            const sessionId = parts[0];
            const sessionDir = path.join(brainDir, sessionId);
            // Small debounce (3 s) for Antigravity brain updates
            const debouncKey = `ag:${sessionId}`;
            const existing = pendingTimers.get(debouncKey);
            if (existing) clearTimeout(existing);
            const timer = setTimeout(() => {
                pendingTimers.delete(debouncKey);
                processAntigravitySession(sessionDir, sessionId);
            }, 3000);
            pendingTimers.set(debouncKey, timer);
        };
        watcher.onDidCreate(onChanged);
        watcher.onDidChange(onChanged);
        context.subscriptions.push(watcher);
    } catch { /* brain dir not watchable */ }
}

// ═════════════════════════════════════════════════════════════════════════════
// Extension lifecycle
// ═════════════════════════════════════════════════════════════════════════════

function activate(context) {
    loadState();

    // 1. Bootstrap all three sources
    bootstrapJsonlSessions();      // VS Code, Windsurf, Trae chatSessions JSONL
    processCursorSessions();       // Cursor globalStorage SQLite
    bootstrapAntigravitySessions(); // Antigravity brain metadata JSON

    // 2. Register live watchers (JSONL + Antigravity) and polling (Cursor)
    registerJsonlWatchers(context);
    registerAntigravityWatcher(context);

    cursorPollTimer = setInterval(processCursorSessions, CURSOR_POLL_MS);
    context.subscriptions.push({ dispose: () => clearInterval(cursorPollTimer) });

    // 3. Single startup breadcrumb
    const ide = detectIde();
    postToDaemon({
        source_ide: ide,
        intent: `[${ide} bridge] activated`,
        decision: `workspace=${activeWorkspacePath()} | machine=${os.hostname()} | user=${os.userInfo().username}`,
        project_path: activeWorkspacePath(),
        tags: ['bridge_activation', ide],
    });
}

function deactivate() {
    clearInterval(cursorPollTimer);
    for (const timer of pendingTimers.values()) clearTimeout(timer);
    pendingTimers.clear();
}

module.exports = { activate, deactivate };

 * Captures complete AI chat sessions from all detected IDE workspaceStorage
 * directories and posts them as single grouped entries to the cortex-sync
 * daemon at http://127.0.0.1:47474/api/remember.
 *
 * One timeline entry per chat session (not per file event).
 * Mirrors the JSONL parsing logic of crates/cortex-sync/src/adapters/vscode_copilot.rs.
 */

'use strict';

const vscode = require('vscode');
const http = require('http');
const fs = require('fs');
const path = require('path');
const os = require('os');
const crypto = require('crypto');

// ─────────────────────────────────────────────────────────────────────────────
// Constants
// ─────────────────────────────────────────────────────────────────────────────

const DAEMON_URL = 'http://127.0.0.1:47474/api/remember';
const REQUEST_TIMEOUT_MS = 5000;

/**
 * How long (ms) a chatSessions JSONL must be unchanged before we commit it.
 * Matches the 10s silence window used by the Rust adapter.
 */
const DEBOUNCE_MS = 10_000;

/** Persistent state file — tracks committed hashes per session. */
const STATE_PATH = path.join(
    os.homedir(), '.cortexast', 'state', 'sync_ext_state.json'
);

// ─────────────────────────────────────────────────────────────────────────────
// In-memory state
// ─────────────────────────────────────────────────────────────────────────────

/** Map of `"ide:sessionId"` → MD5 hash of the last committed (intent, decision). */
let committedHashes = {};

/** Map of filePath → setTimeout handle — debounce pending commits. */
const pendingTimers = new Map();

// ─────────────────────────────────────────────────────────────────────────────
// Persistent state helpers
// ─────────────────────────────────────────────────────────────────────────────

function loadState() {
    try {
        committedHashes = JSON.parse(fs.readFileSync(STATE_PATH, 'utf8')) || {};
    } catch {
        committedHashes = {};
    }
}

function saveState() {
    try {
        fs.mkdirSync(path.dirname(STATE_PATH), { recursive: true });
        fs.writeFileSync(STATE_PATH, JSON.stringify(committedHashes, null, 2), 'utf8');
    } catch { /* best-effort */ }
}

// ─────────────────────────────────────────────────────────────────────────────
// IDE detection
// ─────────────────────────────────────────────────────────────────────────────

function detectIde() {
    const appName = vscode.env.appName.toLowerCase();
    if (appName.includes('cursor'))      return 'cursor';
    if (appName.includes('windsurf'))    return 'windsurf';
    if (appName.includes('trae'))        return 'trae';
    if (appName.includes('antigravity')) return 'antigravity';
    if (appName.includes('claude'))      return 'claudecode';
    return 'vscode';
}

/**
 * Returns all IDE workspaceStorage roots that exist on disk.
 * Each entry has { ide, root } where root is the absolute directory path.
 */
function workspaceStorageRoots() {
    const home = os.homedir();
    let appDataBase;
    if (process.platform === 'darwin') {
        appDataBase = path.join(home, 'Library', 'Application Support');
    } else if (process.platform === 'linux') {
        appDataBase = path.join(home, '.config');
    } else {
        appDataBase = path.join(process.env.APPDATA || home);
    }

    const candidates = [
        { ide: 'vscode',      app: 'Code' },
        { ide: 'cursor',      app: 'Cursor' },
        { ide: 'windsurf',    app: 'Windsurf' },
        { ide: 'trae',        app: 'Trae' },
        { ide: 'antigravity', app: 'Antigravity' },
    ];

    return candidates
        .map(({ ide, app }) => ({
            ide,
            root: path.join(appDataBase, app, 'User', 'workspaceStorage'),
        }))
        .filter(({ root }) => {
            try { return fs.existsSync(root); } catch { return false; }
        });
}

function activeWorkspacePath() {
    return vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || os.homedir();
}

// ─────────────────────────────────────────────────────────────────────────────
// workspaceStorage → project path resolution
// ─────────────────────────────────────────────────────────────────────────────

function decodeFileUri(uri) {
    try {
        const decoded = decodeURIComponent(uri);
        const stripped = decoded.replace(/^file:\/\//, '');
        if (process.platform !== 'win32') {
            // Collapse double/triple leading slashes to single
            return stripped.replace(/^\/{2,}/, '/');
        }
        return stripped;
    } catch {
        return '';
    }
}

function readWorkspaceProjectPath(storageDir) {
    // Strategy 1: workspace.json → folder or workspace field
    try {
        const raw = fs.readFileSync(path.join(storageDir, 'workspace.json'), 'utf8');
        const v = JSON.parse(raw);
        if (v.folder) return decodeFileUri(v.folder);
        if (v.workspace) return path.dirname(decodeFileUri(v.workspace));
    } catch { /* fall through */ }
    // Strategy 2: meta.json → name (unnamed workspaces opened via `code .`)
    try {
        const raw = fs.readFileSync(path.join(storageDir, 'meta.json'), 'utf8');
        const v = JSON.parse(raw);
        if (v.name) return v.name;
    } catch { /* fall through */ }
    return '';
}

// ─────────────────────────────────────────────────────────────────────────────
// Copilot chatSessions JSONL parser
// Mirrors crates/cortex-sync/src/adapters/vscode_copilot.rs — apply_delta_lines
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Accumulate user message texts into intentParts and assistant response
 * texts into decisionParts from a Copilot `requests` array.
 */
function extractFromRequests(requests, intentParts, decisionParts) {
    for (const req of requests) {
        // User message
        const msgText = req?.message?.text;
        if (msgText && typeof msgText === 'string' && msgText.trim()) {
            intentParts.push(msgText.trim());
        }
        // Assistant response parts (kind absent/null = plain text)
        const response = req?.response;
        if (Array.isArray(response)) {
            for (const part of response) {
                if ((part.kind === undefined || part.kind === null) &&
                    typeof part.value === 'string' && part.value.trim()) {
                    decisionParts.push(part.value.trim());
                }
            }
        }
    }
}

/**
 * Parse a VS Code Copilot chatSessions JSONL file (delta log format).
 *
 * Returns { sessionId, intent, decision } or null when there is no useful content.
 *
 * Delta log kinds:
 *   kind=0 — initial snapshot  { v: { sessionId, customTitle, requests[] } }
 *   kind=1 — set operation     { k: ["fieldName"], v: value }
 *   kind=2 — array-append op   { k: ["requests"], v: [items…] }
 */
function parseChatSession(filePath) {
    let raw;
    try { raw = fs.readFileSync(filePath, 'utf8'); } catch { return null; }

    let sessionId = path.basename(filePath, '.jsonl');
    let customTitle = '';
    const intentParts = [];
    const decisionParts = [];

    for (const rawLine of raw.split('\n')) {
        const line = rawLine.trim();
        if (!line) continue;
        let obj;
        try { obj = JSON.parse(line); } catch { continue; }

        const kind = obj.kind;
        if (kind === 0) {
            const v = obj.v;
            if (!v || typeof v !== 'object') continue;
            if (typeof v.sessionId === 'string' && v.sessionId) sessionId = v.sessionId;
            if (typeof v.customTitle === 'string' && v.customTitle) customTitle = v.customTitle;
            if (Array.isArray(v.requests)) {
                extractFromRequests(v.requests, intentParts, decisionParts);
            }
        } else if (kind === 1) {
            const k = obj.k;
            const v = obj.v;
            if (Array.isArray(k)) {
                if (k[0] === 'customTitle' && typeof v === 'string' && v) customTitle = v;
                if (k[0] === 'sessionId'   && typeof v === 'string' && v) sessionId   = v;
            }
        } else if (kind === 2) {
            const k = obj.k;
            const v = obj.v;
            if (Array.isArray(k) && k[0] === 'requests' && Array.isArray(v)) {
                extractFromRequests(v, intentParts, decisionParts);
            }
        }
    }

    const intentRaw  = intentParts.join('\n\n').trim();
    const decisionRaw = decisionParts.join('\n\n').trim();
    if (!intentRaw && !decisionRaw) return null;

    // intent = customTitle (if set) else first user message else decision prefix
    const intent = customTitle || intentRaw || decisionRaw.slice(0, 120);
    return { sessionId, intent, decision: decisionRaw };
}

// ─────────────────────────────────────────────────────────────────────────────
// Hash deduplication
// ─────────────────────────────────────────────────────────────────────────────

/** MD5 fingerprint of (intent, decision) — matches the Rust implementation. */
function computeHash(intent, decision) {
    return crypto
        .createHash('md5')
        .update(intent.trim() + '\0' + decision.trim())
        .digest('hex');
}

// ─────────────────────────────────────────────────────────────────────────────
// HTTP post to cortex-sync daemon
// ─────────────────────────────────────────────────────────────────────────────

function postToDaemon(payload) {
    const data = JSON.stringify(payload);
    const req = http.request(DAEMON_URL, {
        method: 'POST',
        timeout: REQUEST_TIMEOUT_MS,
        headers: {
            'Content-Type': 'application/json',
            'Content-Length': Buffer.byteLength(data),
        },
    }, res => { res.resume(); });
    req.on('timeout', () => req.destroy());
    req.on('error', () => { /* daemon not running — silently skip */ });
    req.write(data);
    req.end();
}

// ─────────────────────────────────────────────────────────────────────────────
// Session file processor
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Parse `filePath`, check dedup hash, and POST to daemon if new/updated.
 *
 * @param {string} filePath  - Absolute path to a chatSessions/*.jsonl file
 * @param {string} ide       - IDE identifier (e.g. "vscode", "cursor")
 * @param {string} projectPath - Workspace root path
 */
function processSessionFile(filePath, ide, projectPath) {
    const parsed = parseChatSession(filePath);
    if (!parsed) return;

    const { sessionId, intent, decision } = parsed;
    const hash = computeHash(intent, decision);
    const stateKey = `${ide}:${sessionId}`;

    if (committedHashes[stateKey] === hash) return; // already up-to-date

    committedHashes[stateKey] = hash;
    saveState();

    postToDaemon({
        source_ide: ide,
        intent,
        decision,
        project_path: projectPath || activeWorkspacePath(),
        tags: ['chat_session', ide],
        tool_calls: [],
        files_touched: [],
    });
}

/**
 * Debounce a session file — schedule processing after DEBOUNCE_MS silence.
 * Resets the timer if called again for the same file (AI still streaming).
 */
function scheduleProcess(filePath, ide, projectPath) {
    const existing = pendingTimers.get(filePath);
    if (existing) clearTimeout(existing);
    const timer = setTimeout(() => {
        pendingTimers.delete(filePath);
        processSessionFile(filePath, ide, projectPath);
    }, DEBOUNCE_MS);
    pendingTimers.set(filePath, timer);
}

// ─────────────────────────────────────────────────────────────────────────────
// Bootstrap: scan existing sessions on activation
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Walk all workspaceStorage directories and immediately process any chat
 * session JSONL files that have not yet been committed.
 */
function bootstrapExistingSessions() {
    for (const { ide, root } of workspaceStorageRoots()) {
        let storageDirs;
        try {
            storageDirs = fs
                .readdirSync(root, { withFileTypes: true })
                .filter(d => d.isDirectory())
                .map(d => path.join(root, d.name));
        } catch { continue; }

        for (const storageDir of storageDirs) {
            const chatDir = path.join(storageDir, 'chatSessions');
            if (!fs.existsSync(chatDir)) continue;
            const projectPath = readWorkspaceProjectPath(storageDir);

            let files;
            try { files = fs.readdirSync(chatDir); } catch { continue; }

            for (const f of files) {
                if (!f.endsWith('.jsonl')) continue;
                processSessionFile(path.join(chatDir, f), ide, projectPath);
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// File watcher — live monitoring of chatSessions writes
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Register VS Code file-system watchers for all IDE workspaceStorage roots.
 * Uses vscode.workspace.createFileSystemWatcher with a glob that matches
 * any chatSessions JSONL file across all workspace hash directories.
 */
function registerChatSessionWatchers(context) {
    for (const { ide, root } of workspaceStorageRoots()) {
        try {
            // Absolute glob — works outside the active workspace folder
            const pattern = new vscode.RelativePattern(
                vscode.Uri.file(root),
                '**/chatSessions/*.jsonl'
            );
            const watcher = vscode.workspace.createFileSystemWatcher(pattern);

            const onChanged = (uri) => {
                const filePath = uri.fsPath;
                // Derive storageDir from the file path:
                //   <root>/<hash>/chatSessions/<uuid>.jsonl
                const rel = path.relative(root, filePath);  // <hash>/chatSessions/<uuid>.jsonl
                const parts = rel.split(path.sep);
                const storageDir = parts.length >= 3 ? path.join(root, parts[0]) : '';
                const projectPath = storageDir
                    ? readWorkspaceProjectPath(storageDir)
                    : activeWorkspacePath();
                scheduleProcess(filePath, ide, projectPath || activeWorkspacePath());
            };

            watcher.onDidCreate(onChanged);
            watcher.onDidChange(onChanged);
            context.subscriptions.push(watcher);
        } catch { /* IDE storage root not accessible */ }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Extension lifecycle
// ─────────────────────────────────────────────────────────────────────────────

function activate(context) {
    loadState();

    // 1. Bootstrap: commit any existing unprocessed sessions
    bootstrapExistingSessions();

    // 2. Watch for live changes
    registerChatSessionWatchers(context);

    // 3. Single startup breadcrumb (low noise)
    const ide = detectIde();
    postToDaemon({
        source_ide: ide,
        intent: `[${ide} bridge] activated`,
        decision: `workspace=${activeWorkspacePath()} | machine=${os.hostname()} | user=${os.userInfo().username}`,
        project_path: activeWorkspacePath(),
        tags: ['bridge_activation', ide],
    });
}

function deactivate() {
    for (const timer of pendingTimers.values()) clearTimeout(timer);
    pendingTimers.clear();
}

module.exports = { activate, deactivate };
