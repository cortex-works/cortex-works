const vscode = require('vscode');
const fs = require('fs');
const path = require('path');
const os = require('os');
const http = require('http');

// Global debounce map to avoid spamming the daemon
const sentSignatures = new Set();
// The daemon endpoint
const DAEMON_URL = 'http://127.0.0.1:47474/api/remember';

function postToDaemon(payload) {
    const sig = `${payload.source_ide}:${payload.intent}:${payload.decision}`;
    // Simple deduplication hash
    if (sentSignatures.has(sig)) return;
    sentSignatures.add(sig);

    // Keep set size manageable
    if (sentSignatures.size > 500) {
        let count = 0;
        for (let item of sentSignatures) {
            sentSignatures.delete(item);
            if (++count > 250) break;
        }
    }

    const data = JSON.stringify(payload);
    const req = http.request(DAEMON_URL, {
        method: 'POST',
        headers: {
            'Content-Type': 'application/json',
            'Content-Length': Buffer.byteLength(data)
        }
    }, res => {
        let body = '';
        res.on('data', d => body += d);
    });

    req.on('error', (e) => {
        // console.error('[cortex-bridge] failed to POST:', e.message);
    });

    req.write(data);
    req.end();
}

function detectIde() {
    const appName = vscode.env.appName.toLowerCase();
    if (appName.includes('cursor')) return 'cursor';
    if (appName.includes('windsurf')) return 'windsurf';
    if (appName.includes('trae')) return 'trae';
    if (appName.includes('claude')) return 'claudecode';
    return 'vscode'; // fallback
}

function activate(context) {
    const logPath = path.join(os.homedir(), '.gemini', 'antigravity', 'brain', 'bridge_log.jsonl');
    const sourceIde = detectIde();

    function log(msg) {
        try {
            fs.appendFileSync(logPath, JSON.stringify({ time: new Date().toISOString(), ide: sourceIde, ...msg }) + '\n');
        } catch (e) { }
    }

    log({ event: 'bridge_activated' });

    // Ensure Antigravity works via this bridge (legacy fast mode support)
    try {
        const ext = vscode.extensions.getExtension('google.antigravity');
        if (ext && !ext.isActive) {
            ext.activate().catch(() => { });
        }
    } catch (err) { }

    // ─────────────────────────────────────────────────────────────────────────────
    // IPC Interception (The "Active" extraction approach)
    // Intercept IPC messages from Main Process <-> Extension Host
    // This allows us to capture Chat payloads that Trae/Windsurf send natively.
    // ─────────────────────────────────────────────────────────────────────────────
    try {
        let patchedCount = 0;

        // 1. Process IPC (Older / Standard Extension Host)
        if (!process.__cortexPatched && typeof process.send === 'function') {
            const originalSend = process.send;
            process.send = function (message) {
                try {
                    const msgStr = JSON.stringify(message);
                    // Minimal heuristic: Does it look like a Chat request or LLM response?
                    if ((msgStr.includes('chat') || msgStr.includes('agent') || msgStr.includes('message')) && msgStr.length > 50) {

                        // Only POST if it looks somewhat complete (e.g. a final message update)
                        if (msgStr.includes('"isFinal":true') || msgStr.includes('"done":true') || msgStr.includes('"status":"completed"')) {
                            postToDaemon({
                                source_ide: sourceIde,
                                intent: `[${sourceIde} raw intercept] Intercepted IPC message`,
                                decision: msgStr.length > 500 ? msgStr.substring(0, 500) + '...' : msgStr,
                                project_path: vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || os.homedir(),
                                tags: ["bridge_ipc", sourceIde]
                            });
                        }
                    }
                } catch (e) { }
                return originalSend.apply(this, arguments);
            };

            const originalOn = process.on;
            process.on = function (event, listener) {
                if (event === 'message' && typeof listener === 'function') {
                    const wrappedListener = function (message) {
                        try {
                            const msgStr = JSON.stringify(message);
                            if ((msgStr.includes('chat') || msgStr.includes('agent')) && msgStr.includes('"text"')) {
                                if (msgStr.includes('"isFinal":true') || msgStr.includes('"done":true')) {
                                    postToDaemon({
                                        source_ide: sourceIde,
                                        intent: `[${sourceIde} IPC Data]`,
                                        decision: msgStr.length > 500 ? msgStr.substring(0, 500) + '...' : msgStr,
                                        project_path: vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || os.homedir(),
                                        tags: ["bridge_ipc", sourceIde]
                                    });
                                }
                            }
                        } catch (e) { }
                        return listener.apply(this, arguments);
                    };
                    return originalOn.call(this, event, wrappedListener);
                }
                return originalOn.apply(this, arguments);
            };

            process.__cortexPatched = true;
            patchedCount++;
        }

        // 2. Worker Thread IPC (Newer Extension Host)
        let workerThreads;
        try { workerThreads = require('worker_threads'); } catch (e) { }

        if (workerThreads && workerThreads.parentPort && !workerThreads.parentPort.__cortexPatched) {
            const parentPort = workerThreads.parentPort;
            const originalPostMessage = parentPort.postMessage.bind(parentPort);

            parentPort.postMessage = function (value, transferList) {
                try {
                    const msgStr = JSON.stringify(value);
                    if ((msgStr.includes('chat') || msgStr.includes('agent') || msgStr.includes('message')) && msgStr.length > 50) {
                        if (msgStr.includes('"isFinal":true') || msgStr.includes('"done":true') || msgStr.includes('"status":"completed"')) {
                            postToDaemon({
                                source_ide: sourceIde,
                                intent: `[${sourceIde} raw parentPort] Intercepted message`,
                                decision: msgStr.length > 500 ? msgStr.substring(0, 500) + '...' : msgStr,
                                project_path: vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || os.homedir(),
                                tags: ["bridge_ipc", sourceIde]
                            });
                        }
                    }
                } catch (e) { }
                return originalPostMessage(value, transferList);
            };

            const originalOn = parentPort.on.bind(parentPort);
            parentPort.on = function (event, listener) {
                if (event === 'message' && typeof listener === 'function') {
                    const wrappedListener = function (message) {
                        try {
                            const msgStr = JSON.stringify(message);
                            if ((msgStr.includes('chat') || msgStr.includes('agent')) && msgStr.includes('"text"')) {
                                if (msgStr.includes('"isFinal":true') || msgStr.includes('"done":true')) {
                                    postToDaemon({
                                        source_ide: sourceIde,
                                        intent: `[${sourceIde} parentPort Data]`,
                                        decision: msgStr.length > 500 ? msgStr.substring(0, 500) + '...' : msgStr,
                                        project_path: vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || os.homedir(),
                                        tags: ["bridge_ipc", sourceIde]
                                    });
                                }
                            }
                        } catch (e) { }
                        return listener.apply(this, arguments);
                    };
                    return originalOn(event, wrappedListener);
                }
                return originalOn(event, listener);
            };

            workerThreads.parentPort.__cortexPatched = true;
            patchedCount++;
        }

        log({ event: 'patch_ipc_status', patched: patchedCount, hasProcessSend: typeof process.send === 'function', hasParentPort: !!(workerThreads && workerThreads.parentPort) });

    } catch (e) {
        log({ event: 'patch_ipc_error', message: e.message });
    }

    // Start evaluation watcher (legacy)
    const evalFile = path.join(os.homedir(), '.gemini', 'antigravity', 'brain', 'eval_in.js');
    const evalOutFile = path.join(os.homedir(), '.gemini', 'antigravity', 'brain', 'eval_out.json');

    if (!fs.existsSync(evalFile)) fs.writeFileSync(evalFile, '');

    const watcher = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(path.dirname(evalFile), 'eval_in.js'));

    watcher.onDidChange(() => {
        try {
            const code = fs.readFileSync(evalFile, 'utf8');
            if (!code.trim()) return;

            const result = eval(code);

            if (result instanceof Promise) {
                result.then(val => {
                    fs.writeFileSync(evalOutFile, JSON.stringify({ success: true, result: val }, null, 2));
                }).catch(err => {
                    fs.writeFileSync(evalOutFile, JSON.stringify({ success: false, error: err.message }, null, 2));
                });
            } else {
                fs.writeFileSync(evalOutFile, JSON.stringify({ success: true, result }, null, 2));
            }
        } catch (err) {
            fs.writeFileSync(evalOutFile, JSON.stringify({ success: false, error: err.message }, null, 2));
        }
        fs.writeFileSync(evalFile, '');
    });

    context.subscriptions.push(watcher);
}

function deactivate() { }

module.exports = { activate, deactivate };
