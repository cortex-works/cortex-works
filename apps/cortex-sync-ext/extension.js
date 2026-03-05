const vscode = require('vscode');
const fs = require('fs');
const path = require('path');
const os = require('os');
const http = require('http');

// ─────────────────────────────────────────────────────────────────────────────
// CORTEX CHAT — UI-level compression + Copilot injection
// Flow: User types Thai/any language → local LLM compresses → injected into Copilot chat
// ─────────────────────────────────────────────────────────────────────────────
const COMPRESS_PORT_RANGE = [8080, 8081, 8082, 8083, 8084, 8085, 8086, 8087, 8088, 8089];
const COMPRESS_SYSTEM = 'You are a prompt compressor. Convert the user input into dense Robot Language format: [ACT]: <verb-first action ≤20 words> [FILE]: <relevant files or "none"> [LOGIC]: <key reasoning bullets> Output ONLY the Robot Language. No explanation.';

function probePort(port) {
    return new Promise(resolve => {
        const req = http.request({ hostname: '127.0.0.1', port, path: '/v1/local/chat/completions', method: 'HEAD' }, () => resolve(port));
        req.on('error', () => resolve(null));
        req.setTimeout(300, () => { req.destroy(); resolve(null); });
        req.end();
    });
}

async function findLocalPort() {
    for (const port of COMPRESS_PORT_RANGE) {
        const found = await probePort(port);
        if (found) return found;
    }
    return null;
}

function callLocalLLM(port, userPrompt) {
    return new Promise((resolve, reject) => {
        const body = JSON.stringify({
            messages: [
                { role: 'system', content: COMPRESS_SYSTEM },
                { role: 'user', content: userPrompt }
            ],
            max_tokens: 200,
            temperature: 0.0
        });
        const req = http.request({
            hostname: '127.0.0.1', port,
            path: '/v1/local/chat/completions',
            method: 'POST',
            headers: { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body) }
        }, res => {
            let data = '';
            res.on('data', d => data += d);
            res.on('end', () => {
                try {
                    const json = JSON.parse(data);
                    resolve(json.choices[0].message.content.trim());
                } catch (e) { reject(new Error('Parse error: ' + data.substring(0, 200))); }
            });
        });
        req.on('error', reject);
        req.setTimeout(8000, () => { req.destroy(); reject(new Error('Timeout')); });
        req.write(body);
        req.end();
    });
}

async function cortexChatCommand() {
    // Step 1: get user input
    const rawInput = await vscode.window.showInputBox({
        prompt: 'Cortex Chat — พิมพ์ภาษาไทยหรืออังกฤษ (จะถูกบีบอัดก่อนส่ง Copilot)',
        placeHolder: 'e.g. ช่วยแก้บักใน login.rs หน่อย',
        ignoreFocusOut: true
    });
    if (!rawInput || !rawInput.trim()) return;

    // Step 2: check if already Robot Language — skip compression
    const alreadyRL = /^\[ACT\]:|^\[FILE\]:|^\[LOGIC\]:/.test(rawInput.trim());
    let payload = rawInput.trim();

    if (!alreadyRL) {
        // Step 3: find local proxy port
        const statusMsg = vscode.window.setStatusBarMessage('$(loading~spin) Cortex: compressing...', 10000);
        try {
            const port = await findLocalPort();
            if (!port) {
                // Proxy offline — warn and send raw
                const choice = await vscode.window.showWarningMessage(
                    'Cortex proxy offline (port 8080-8089). Send uncompressed?',
                    'Send Raw', 'Cancel'
                );
                if (choice !== 'Send Raw') { statusMsg.dispose(); return; }
            } else {
                payload = await callLocalLLM(port, rawInput);
            }
        } catch (e) {
            vscode.window.showWarningMessage(`Cortex compress error: ${e.message}. Sending raw.`);
        } finally {
            statusMsg.dispose();
        }
    }

    // Step 4: inject into Copilot chat and submit
    await vscode.commands.executeCommand('workbench.action.chat.open', { query: payload });
    // Small delay to let the chat panel populate, then submit
    setTimeout(async () => {
        try {
            await vscode.commands.executeCommand('workbench.action.chat.acceptInput');
        } catch (_) {
            // Fallback: copy to clipboard so user can paste manually
            await vscode.env.clipboard.writeText(payload);
            vscode.window.showInformationMessage('Cortex: copied to clipboard — paste into Copilot chat (Cmd+V then Enter)');
        }
    }, 400);
}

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

    // ─── Cortex Chat command ────────────────────────────────────────────────────
    const chatCmd = vscode.commands.registerCommand('cortex.chat', cortexChatCommand);
    context.subscriptions.push(chatCmd);

    // Status bar button for quick access
    const statusBar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 1000);
    statusBar.command = 'cortex.chat';
    statusBar.text = '$(robot) Cortex Chat';
    statusBar.tooltip = 'Cortex: Compress & Send to Copilot (Alt+Shift+C)';
    statusBar.show();
    context.subscriptions.push(statusBar);
    // ───────────────────────────────────────────────────────────────────────────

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
