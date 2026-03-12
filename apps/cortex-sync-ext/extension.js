/**
 * cortex-sync Bridge — VS Code Extension
 *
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
