const vscode = require('vscode');
const http = require('http');

// ─────────────────────────────────────────────────────────────────────────────
// CORTEX CHAT EXTENSION — UI-level compression + Copilot injection
//
// Flow: User presses Alt+Shift+C  →  showInputBox  →  local GGUF LLM compresses
//       to Robot Language  →  injected into Copilot chat panel + auto-submitted
//
// The Cloud LLM (Copilot / Anthropic) NEVER sees raw Thai or verbose English.
// ─────────────────────────────────────────────────────────────────────────────

const PORT_RANGE = [8080, 8081, 8082, 8083, 8084, 8085, 8086, 8087, 8088, 8089];

const COMPRESS_SYSTEM =
    'You are a minimal English translator. Translate the user input to shortest possible English.
' +
    'Rules: max 15 words, no labels, no [ACT]/[FILE]/[LOGIC], no punctuation unless needed, remove filler words, use shortest synonyms.
' +
    'Output ONLY the translation. Nothing else.
' +
    'Examples: "ช่วยแก้บักใน login.rs" → "fix bug login.rs" | "ทดสอบว่าใช้งานได้ไหม" → "test works?" | "อธิบายวิธีการทำงานของ proxy" → "explain proxy flow"\'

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
        const body = JSON.stringify({
            messages: [
                { role: 'system', content: COMPRESS_SYSTEM },
                { role: 'user', content: userPrompt }
            ],
            max_tokens: 200,
            temperature: 0.0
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
                    resolve(json.choices[0].message.content.trim());
                } catch (e) {
                    reject(new Error('Parse error: ' + data.substring(0, 200)));
                }
            });
        });

        req.on('error', reject);
        req.setTimeout(8000, () => { req.destroy(); reject(new Error('Timeout after 8s')); });
        req.write(body);
        req.end();
    });
}

// ── Main command ──────────────────────────────────────────────────────────────
async function cortexChatCommand() {
    // 1. Get user input
    const rawInput = await vscode.window.showInputBox({
        prompt: 'Cortex Chat — พิมพ์ภาษาไทยหรืออังกฤษ (บีบอัดก่อนส่ง Copilot อัตโนมัติ)',
        placeHolder: 'e.g.  ช่วยแก้บักใน login.rs หน่อย  /  fix null check in auth handler',
        ignoreFocusOut: true
    });
    if (!rawInput || !rawInput.trim()) return;

    // 2. Skip compression if already Robot Language
    const alreadyRL = /^\[ACT\]:|^\[FILE\]:|^\[LOGIC\]:/.test(rawInput.trim());
    let payload = rawInput.trim();

    if (!alreadyRL) {
        const statusBar = vscode.window.setStatusBarMessage('$(loading~spin) Cortex: compressing…', 12000);
        try {
            const port = await findLocalPort();

            if (!port) {
                const choice = await vscode.window.showWarningMessage(
                    'Cortex proxy offline (ports 8080-8089 unreachable). Proceed with uncompressed input?',
                    'Send Raw', 'Cancel'
                );
                if (choice !== 'Send Raw') { statusBar.dispose(); return; }
            } else {
                payload = await callLocalLLM(port, rawInput);
            }
        } catch (e) {
            vscode.window.showWarningMessage(`Cortex compress error: ${e.message}. Sending raw input.`);
        } finally {
            statusBar.dispose();
        }
    }

    // 3. Inject into Copilot chat and auto-submit
    try {
        await vscode.commands.executeCommand('workbench.action.chat.open', { query: payload });
        // Give the chat panel time to populate before submitting
        setTimeout(async () => {
            try {
                await vscode.commands.executeCommand('workbench.action.chat.acceptInput');
            } catch (_) {
                // acceptInput failed — fall back to clipboard
                await vscode.env.clipboard.writeText(payload);
                vscode.window.showInformationMessage(
                    'Cortex: Robot Language copied to clipboard — paste into Copilot chat (⌘V / Ctrl+V then Enter)'
                );
            }
        }, 400);
    } catch (e) {
        // chat.open not available — clipboard fallback
        await vscode.env.clipboard.writeText(payload);
        vscode.window.showInformationMessage(
            'Cortex: Robot Language copied to clipboard — paste into Copilot chat'
        );
    }
}

// ── Extension lifecycle ───────────────────────────────────────────────────────
function activate(context) {
    // Register command
    const cmd = vscode.commands.registerCommand('cortex.chat', cortexChatCommand);
    context.subscriptions.push(cmd);

    // Status bar button — Left side, high priority so it's always visible
    const statusBar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 500);
    statusBar.command = 'cortex.chat';
    statusBar.text = '$(zap) Cortex Chat';
    statusBar.tooltip = 'Click to compress & send to Copilot\n(or Cmd+Shift+P → "Cortex")';
    statusBar.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground');
    statusBar.show();
    context.subscriptions.push(statusBar);

    // Startup notification — helps user discover the button
    vscode.window.showInformationMessage(
        'Cortex Chat ready! Click $(zap) Cortex Chat in the status bar (bottom-left) or run "Cortex: Compress" from Command Palette.',
        'Open Now'
    ).then(choice => {
        if (choice === 'Open Now') vscode.commands.executeCommand('cortex.chat');
    });
}

function deactivate() {}

module.exports = { activate, deactivate };
