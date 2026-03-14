const path = require('path');
const {
  CortexChatViewProvider,
  DEFAULT_IDE_SETTINGS,
} = require(path.join(__dirname, '..', 'extension.js'));

function fail(message) {
  console.error(`verify-webview: ${message}`);
  process.exit(1);
}

const provider = new CortexChatViewProvider({
  globalState: {
    get() { return {}; },
    async update() {},
  },
});

const html = provider._html('/tmp/cortex-workspace', DEFAULT_IDE_SETTINGS);

if (typeof html !== 'string' || !/<script\b/.test(html)) {
  fail('webview HTML was not generated correctly');
}

if (html.includes('${')) {
  fail('unresolved template placeholder found in generated HTML');
}

const scriptMatch = html.match(/<script\b[^>]*>\n([\s\S]*)\n<\/script>/);
if (!scriptMatch) {
  fail('could not extract inline webview script');
}

const scriptBody = scriptMatch[1];

for (let index = 0; index < scriptBody.length; index++) {
  const code = scriptBody.charCodeAt(index);
  if ((code >= 0 && code < 9) || (code > 13 && code < 32)) {
    fail(`generated webview JS contains control character 0x${code.toString(16)} at offset ${index}`);
  }
}

// Step 1: syntax check
try {
  new Function(scriptBody);
} catch (error) {
  fail(`generated webview JS is invalid: ${error.message}`);
}

// Step 2: verify all required element IDs are in the HTML
const requiredIds = [
  'id="btn"',
  'id="inp"',
  'id="save-settings-btn"',
  'id="s-ide-type"',
  'id="s-norm-prompt"',
  'id="s-think-mode"',
  'id="s-benchmark-text"',
  'id="benchmark-model-list"',
  'id="add-benchmark-model-btn"',
  'id="run-benchmark-btn"',
  'id="s-shortcut-mac"',
  'id="s-shortcut-linux"',
  'id="s-shortcut-windows"',
  'id="hist-refresh-btn"',
];

for (const marker of requiredIds) {
  if (!html.includes(marker)) {
    fail(`missing required webview element: ${marker}`);
  }
}

// Step 3: runtime execution — actually RUN the IIFE with mocked DOM/APIs.
// This catches null-deref and other runtime errors that only appear in VS Code webview.
{
  const elements = {};
  for (const mm of html.matchAll(/\bid="([^"]+)"/g)) {
    const id = mm[1];
    elements[id] = {
      textContent: '', innerHTML: '', style: {},
      classList: {
        _s: new Set(),
        toggle(c, v) { const h = this._s.has(c); (v === undefined ? !h : v) ? this._s.add(c) : this._s.delete(c); },
        add(c) { this._s.add(c); }, remove(c) { this._s.delete(c); },
        contains(c) { return this._s.has(c); },
      },
      addEventListener() {},
      querySelectorAll() { return []; },
      querySelector() { return mkEl(); },
      insertBefore() {}, appendChild() {},
      firstChild: null, scrollTop: 0, scrollHeight: 0,
      value: '', focus() {},
      getAttribute() { return null; }, setAttribute() {},
      closest() { return null; },
      parentNode: { removeChild() {} },
    };
  }

  function mkEl() {
    return {
      textContent: '', innerHTML: '', style: {},
      classList: { toggle() {}, add() {}, remove() {}, contains() { return false; } },
      appendChild() {}, addEventListener() {},
      querySelector() { return mkEl(); }, querySelectorAll() { return []; },
      parentNode: { removeChild() {} },
      getAttribute() { return null; }, setAttribute() {},
      value: '', focus() {}, closest() { return null; },
    };
  }

  const mockDoc = {
    getElementById(id) {
      return elements[id] || null;
    },
    createElement() { return mkEl(); },
    querySelectorAll() { return []; },
  };

  try {
    const fn = new Function(
      'acquireVsCodeApi', 'document', 'window', 'navigator', 'fetch',
      'setTimeout', 'setInterval', 'clearTimeout', 'confirm',
      'parseInt', 'Date', 'Math', 'Promise', 'encodeURIComponent',
      'JSON', 'String', 'isNaN', 'console', 'AbortController', 'Object', 'Array', 'process',
      scriptBody
    );
    fn(
      () => ({ postMessage() {} }),
      mockDoc,
      { addEventListener() {} },
      { clipboard: { readText() { return Promise.resolve(''); } } },
      () => Promise.resolve({ ok: true, json() { return Promise.resolve([]); } }),
      () => 0, () => 0, () => {},
      () => true,
      parseInt, Date, Math, Promise, encodeURIComponent,
      JSON, String, isNaN, console,
      class AbortController { constructor() { this.signal = {}; } abort() {} },
      Object, Array, { platform: 'darwin' }
    );
  } catch (error) {
    // Annotate with source line if possible
    const lines = scriptBody.split('\n');
    const lm = error.stack && error.stack.match(/<anonymous>:(\d+)/);
    const lineInfo = lm ? ` (webview script line ${lm[1]}: ${(lines[parseInt(lm[1]) - 1] || '').trim()})` : '';
    fail(`webview IIFE runtime error: ${error.message}${lineInfo}`);
  }
}

console.log('verify-webview: ok');
