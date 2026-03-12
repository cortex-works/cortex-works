const vscode = require('vscode');
const http = require('http');
const os = require('os');

const DAEMON_URL = 'http://127.0.0.1:47474/api/remember';
const REQUEST_TIMEOUT_MS = 3000;
const MAX_SIGNATURES = 500;
const MAX_DECISION_LENGTH = 1000;
const MAX_SELECTION_LENGTH = 400;

const sentSignatures = new Map();

function truncate(value, maxLength) {
    if (!value) {
        return '';
    }

    return value.length > maxLength
        ? `${value.slice(0, maxLength)}...`
        : value;
}

function workspacePath() {
    return vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || os.homedir();
}

function rememberSignature(signature) {
    if (sentSignatures.has(signature)) {
        return false;
    }

    sentSignatures.set(signature, Date.now());
    while (sentSignatures.size > MAX_SIGNATURES) {
        const oldestKey = sentSignatures.keys().next().value;
        if (!oldestKey) {
            break;
        }

        sentSignatures.delete(oldestKey);
    }

    return true;
}

function forgetSignature(signature) {
    sentSignatures.delete(signature);
}

function postToDaemon(payload) {
    const signature = `${payload.source_ide}:${payload.intent}:${payload.decision}`;
    if (!rememberSignature(signature)) {
        return;
    }

    const data = JSON.stringify(payload);
    const req = http.request(DAEMON_URL, {
        method: 'POST',
        timeout: REQUEST_TIMEOUT_MS,
        headers: {
            'Content-Type': 'application/json',
            'Content-Length': Buffer.byteLength(data)
        }
    }, res => {
        res.resume();
    });

    req.on('timeout', () => {
        forgetSignature(signature);
        req.destroy();
    });

    req.on('error', () => {
        forgetSignature(signature);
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
    return 'vscode';
}

function buildDocumentSummary(document, eventName) {
    return truncate([
        `event=${eventName}`,
        `file=${document.uri.fsPath}`,
        `language=${document.languageId}`,
        `lines=${document.lineCount}`,
        `dirty=${document.isDirty}`
    ].join(' | '), MAX_DECISION_LENGTH);
}

function buildSelectionSummary(editor) {
    if (!editor || editor.selection.isEmpty || editor.document.uri.scheme !== 'file') {
        return '';
    }

    const text = editor.document.getText(editor.selection).trim();
    if (!text) {
        return '';
    }

    const { start, end } = editor.selection;
    return truncate([
        `selection=${start.line + 1}:${start.character + 1}-${end.line + 1}:${end.character + 1}`,
        `file=${editor.document.uri.fsPath}`,
        `text=${text.replace(/\s+/g, ' ')}`
    ].join(' | '), MAX_SELECTION_LENGTH);
}

function emitBridgeEvent(sourceIde, intent, decision, tags) {
    if (!decision) {
        return;
    }

    postToDaemon({
        source_ide: sourceIde,
        intent,
        decision,
        project_path: workspacePath(),
        tags
    });
}

function activate(context) {
    const sourceIde = detectIde();

    emitBridgeEvent(
        sourceIde,
        `[${sourceIde} bridge] activated`,
        `workspace=${workspacePath()}`,
        ['bridge_activation', sourceIde]
    );

    context.subscriptions.push(
        vscode.workspace.onDidOpenTextDocument(document => {
            if (document.uri.scheme !== 'file') {
                return;
            }

            emitBridgeEvent(
                sourceIde,
                `[${sourceIde} document] opened`,
                buildDocumentSummary(document, 'opened'),
                ['document_open', sourceIde]
            );
        }),
        vscode.workspace.onDidSaveTextDocument(document => {
            if (document.uri.scheme !== 'file') {
                return;
            }

            emitBridgeEvent(
                sourceIde,
                `[${sourceIde} document] saved`,
                buildDocumentSummary(document, 'saved'),
                ['document_save', sourceIde]
            );
        }),
        vscode.window.onDidChangeActiveTextEditor(editor => {
            if (!editor || editor.document.uri.scheme !== 'file') {
                return;
            }

            emitBridgeEvent(
                sourceIde,
                `[${sourceIde} editor] active`,
                buildDocumentSummary(editor.document, 'active_editor'),
                ['active_editor', sourceIde]
            );
        }),
        vscode.window.onDidChangeTextEditorSelection(event => {
            const summary = buildSelectionSummary(event.textEditor);
            if (!summary) {
                return;
            }

            emitBridgeEvent(
                sourceIde,
                `[${sourceIde} selection] changed`,
                summary,
                ['selection', sourceIde]
            );
        }),
        vscode.workspace.onDidChangeWorkspaceFolders(event => {
            const added = event.added.map(folder => folder.uri.fsPath).join(', ') || 'none';
            const removed = event.removed.map(folder => folder.uri.fsPath).join(', ') || 'none';

            emitBridgeEvent(
                sourceIde,
                `[${sourceIde} workspace] folders_changed`,
                truncate(`added=${added} | removed=${removed}`, MAX_DECISION_LENGTH),
                ['workspace_folders', sourceIde]
            );
        }),
        vscode.window.onDidChangeWindowState(state => {
            emitBridgeEvent(
                sourceIde,
                `[${sourceIde} window] state`,
                `focused=${state.focused}`,
                ['window_state', sourceIde]
            );
        })
    );
}

function deactivate() {
    sentSignatures.clear();
}

module.exports = { activate, deactivate };
