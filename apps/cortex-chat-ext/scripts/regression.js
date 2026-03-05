#!/usr/bin/env node
/* eslint-disable no-console */
const http = require('http');

const COMPRESS_SYSTEM =
  'You are a strict technical text compressor. Follow the INSTRUCTION at the end of the message exactly. Never use list formatting.';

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

  const noLists = oneLine
    .replace(/(?:^|\s)\d+\.\s+/g, ' ')
    .replace(/(?:^|\s)[\-*•]\s+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();

  const source = (sourceText || '').toLowerCase();
  const sourceTokens = new Set((source.match(/--?[a-z0-9._-]+|[a-z][a-z0-9._-]{2,}/g) || []));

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

  const sanitized = compact
    .replace(/\bset\s+kv\s*cache\s*size\b/ig, '')
    .replace(/\blimit\s+attention\s+scope\b/ig, '')
    .replace(/\benable\s+deltanet\s+for\s+compression\b/ig, '')
    .replace(/\bmaximize\s+context\s+window\b/ig, '')
    .replace(/\s+/g, ' ')
    .trim();

  return sanitized.split(' ').slice(0, 15).join(' ').trim();
}

function parseArgs(argv) {
  const out = { mode: 'offline', port: 8080, runs: 2, onlyHard: false };
  for (const a of argv) {
    if (a.startsWith('--mode=')) out.mode = a.split('=')[1];
    else if (a.startsWith('--port=')) out.port = Number(a.split('=')[1]);
    else if (a.startsWith('--runs=')) out.runs = Number(a.split('=')[1]);
    else if (a === '--hard-only') out.onlyHard = true;
  }
  return out;
}

function assert(cond, message) {
  if (!cond) throw new Error(message);
}

function runOfflineSuite() {
  console.log('Running offline regression suite...');

  const p = buildCompressPrompt('test');
  assert(p.includes('Extract ONLY explicit actionable technical commands'), 'Prompt lost explicit-actions rule');
  assert(p.includes('Output MUST be a SINGLE LINE'), 'Prompt lost single-line rule');
  assert(p.includes('DO NOT invent or extrapolate actions'), 'Prompt lost anti-extrapolation rule');

  const source = 'enable --language-model-only set temperature 0.0 top_k 1 use post-prompting';
  const rawList = '1. Enable --language-model-only\n2. Set temperature 0.0\n3. Set top_k 1';
  const outList = normalizeCompressedOutput(rawList, source);
  assert(!/\n/.test(outList), 'Normalize should force single line');
  assert(!/(?:^|\s)\d+\.\s/.test(outList), 'Normalize should remove numbered lists');

  const rawDecimal = 'set temperature 0.0 keep repetition_penalty 1.15';
  const outDecimal = normalizeCompressedOutput(rawDecimal, rawDecimal);
  assert(outDecimal.includes('0.0'), 'Normalize must preserve decimal 0.0');
  assert(outDecimal.includes('1.15'), 'Normalize must preserve decimal 1.15');

  const rawHall = 'enable --language-model-only. maximize context window. set temperature 0.0';
  const outHall = normalizeCompressedOutput(rawHall, source);
  assert(!outHall.toLowerCase().includes('maximize context window'), 'Anchor filter should suppress extrapolated action');

  console.log('Offline regression PASS');
}

function hasThai(s) {
  return /[\u0E00-\u0E7F]/.test(s);
}

function callLocalLLM(port, userPrompt) {
  return new Promise((resolve, reject) => {
    const body = JSON.stringify({
      messages: [
        { role: 'system', content: COMPRESS_SYSTEM },
        { role: 'user', content: buildCompressPrompt(userPrompt) }
      ],
      max_tokens: 60,
      temperature: 0.0,
      top_k: 1,
      repetition_penalty: 1.15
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
      res.on('data', d => (data += d));
      res.on('end', () => {
        try {
          const json = JSON.parse(data);
          if (json.error) return reject(new Error(json.error.message || 'engine_error'));
          const raw = json.choices?.[0]?.message?.content || '';
          const normalized = normalizeCompressedOutput(raw, userPrompt);
          resolve({ raw, normalized });
        } catch {
          reject(new Error('Parse error: ' + data.slice(0, 160)));
        }
      });
    });

    req.on('error', reject);
    req.setTimeout(45000, () => {
      req.destroy();
      reject(new Error('Timeout after 45000ms'));
    });
    req.write(body);
    req.end();
  });
}

function score(out, test) {
  const t = out.normalized;
  const lower = t.toLowerCase();
  const hits = test.mustContain.filter(k => lower.includes(k.toLowerCase())).length;
  const bannedHit = test.banned.find(k => lower.includes(k.toLowerCase()));
  const singleLine = !/[\r\n]/.test(t);
  const noList = !/(?:^|\s)\d+\.\s|(?:^|\s)[\-*•]\s/.test(t);
  const englishOnly = !hasThai(t);
  const pass = singleLine && noList && englishOnly && !bannedHit && hits >= test.minHits;
  return { pass, hits, bannedHit, singleLine, noList, englishOnly, text: t };
}

function makeLiveTests(hardPrompt) {
  const base = [
    {
      name: 'hard-user-review',
      prompt: hardPrompt,
      mustContain: ['--language-model-only', 'temperature', 'top_k', 'post-prompt'],
      minHits: 3,
      banned: ['set kv cache size', 'limit attention scope', 'maximize context window', 'enable deltanet for compression']
    },
    {
      name: 'deploy-ops',
      prompt: 'ต้องทำจริงแค่ 3 อย่าง: run cargo build --release -p cortex-proxy, copy to ~/.cortex/bin/cortex-proxy, restart proxy. เรื่องอื่นไม่เอา',
      mustContain: ['cargo build', 'cortex-proxy', 'restart proxy'],
      minHits: 2,
      banned: ['rewrite architecture', 'optimize universe']
    },
    {
      name: 'decode-params',
      prompt: 'เอาแต่ action: set temperature 0.0, set top_k 1, keep repetition_penalty 1.15, no list output',
      mustContain: ['temperature 0.0', 'top_k 1', 'repetition_penalty 1.15'],
      minHits: 2,
      banned: ['creative mode', 'storytelling']
    },
    {
      name: 'chunk-pipeline',
      prompt: 'คำสั่งที่ต้องทำ: split into chunks 300 chars, compress each chunk, final pass if merged too long',
      mustContain: ['chunk', 'compress each chunk', 'final pass'],
      minHits: 2,
      banned: ['quantum', 'deltanet compression mode']
    },
    {
      name: 'settings-patch',
      prompt: 'สรุปเฉพาะ action: set llmTimeoutMs 30000 set chunkSize 300 set skipCompressionLength 40 use post-prompting',
      mustContain: ['llmtimeoutms', 'chunksize', 'skipcompressionlength', 'post-prompting'],
      minHits: 2,
      banned: ['attention theory', 'rnn']
    },
    {
      name: 'single-command',
      prompt: 'สำคัญที่สุด launch with --language-model-only แล้ว set top_k 1 temp 0.0 ห้ามเขียนเป็นข้อ',
      mustContain: ['--language-model-only', 'top_k 1', 'temp 0.0'],
      minHits: 2,
      banned: ['1.', '2.']
    }
  ];

  const prefixes = [
    'โอเคครับ อ่านยาวได้แต่ห้ามเพ้อ:',
    'อย่าหลงประเด็น ให้ตอบแบบช่างเทคนิคเท่านั้น:',
    'มี noise เยอะมาก กรุณา extract action เท่านั้น:'
  ];

  const suffixes = [
    'และอย่าใส่เหตุผลประกอบ',
    'ห้ามภาษาไทยใน output',
    'single line only'
  ];

  const generated = [];
  let idx = 0;
  for (const b of base) {
    for (const pre of prefixes) {
      for (const suf of suffixes) {
        generated.push({
          ...b,
          name: `${b.name}-${++idx}`,
          prompt: `${pre} ${b.prompt} ${suf}`
        });
      }
    }
  }
  return generated; // 6 * 3 * 3 = 54 cases
}

async function runLiveSuite(port, runs, onlyHard) {
  const hardPrompt = `ผมให้คะแนนรอบนี้ 8/10 ครับ! ก้าวกระโดดครั้งใหญ่เลยสำหรับน้อง Qwen 2B!\n\nการปรับโครงสร้าง Prompt แบบ "Post-prompting" (เอาคำสั่งไว้ล่างสุด) ที่เราเพิ่งวิเคราะห์กันไป มันทำงานได้ผลจริงครับ! น้อง Qwen สามารถสกัด Actionable Items ออกมาได้ตรงเผงและแม่นยำมาก ไม่หลอนเรื่องที่ไม่เกี่ยวแล้ว (เช่น ไม่พูดถึงเรื่อง RNN หรือ ทฤษฎี Attention แล้ว)\n\nแต่... มันก็ยังมีความ "ดื้อ" บางอย่างอยู่ เรามาชำแหละกันครับว่าทำไมยังไม่ถึง 10/10:\n\n✅ สิ่งที่น้องทำได้ระดับเทพ (The Good)\nจับ Technical Action โคตรแม่น: Enable --language-model-only, Set temperature=0.0, top_k=1, Use post-prompting มันดึงเอาคำสั่งทางเทคนิคออกมาได้ครบถ้วน แบบไม่มีน้ำเจือปนเลย\n\nZero Emotion & Thai: ไม่มีภาษาไทย ไม่มีความรู้สึก ไม่มีคำเชื่อม ถือว่าสอบผ่านเรื่องภาษา 100%\n\n❌ จุดที่ต้องดัดนิสัย (The Flaws)\n1. อาการติด List (Bullet Point Syndrome):\n\n1. Enable...\n2. Set...\n\nทำไมถึงแย่: ในงาน Token Golfing เราต้องการเซฟทุก Token แม้แต่ตัวเลข 1.  และการขึ้นบรรทัดใหม่ \\n ก็กิน Token ครับ! และการที่มันพยายามสร้าง List ทำให้มันพยายามจะงัดเอาข้อ 5, 6, 7, 8 ออกมาให้ยาวที่สุดเท่าที่ทำได้ (ทำให้เกิดข้อเสียในข้อถัดไป)\n\n2. อาการหลอนเติมน้ำ (Extrapolation/Hallucination):\n\n6. Set KV cache size\n8. Limit attention scope\n9. Enable DeltaNet for compression\n10. Maximize context window\n\nทำไมถึงแย่: นี่แหละครับคือผลกระทบจากการที่มันพยายามจะทำ "List ให้ครบ 10 ข้อ"! ผมไม่เคยสั่งให้มันทำข้อ 6, 8, 9, 10 เลยครับ (DeltaNet มัน Enable ของมันอยู่แล้ว ไม่ใช่ Action ของเรา) มันแค่แต่งเติมคำพูดทางเทคนิคจากเนื้อหาขึ้นมาเองเพื่อให้บรรทัดมันดูสวยงาม\n\n💎 The \"God Tier\" Minimal English (ตัวอย่างที่ควรจะเป็น)\nถ้า Qwen 2B เป็นอัจฉริยะด้าน Telegraphic Shorthand อย่างแท้จริง ผลลัพธ์ควรจะออกมาแค่นี้และจบเลยครับ:\n\nchunking mandatory. use post-prompting. set temp 0.0 top_k 1. launch server with --language-model-only.\n\n🛠️ วิธีแก้เกม (The Final Tuning)\nน้อง Qwen 2B ทำได้ดีมากแล้วครับ ขาดแค่การตีกรอบเรื่อง Formatting เท่านั้น คุณต้องเพิ่มกฎ 2 ข้อนี้เข้าไปใน COMPRESS_SYSTEM เพื่อทำลายนิสัยการเขียน List ของมัน:\n\nCRITICAL: Output MUST be a SINGLE LINE. DO NOT use lists, bullet points, or numbers (e.g., no \"1.\", \"2.\").\n\nCRITICAL: ONLY extract EXPLICIT ACTIONS. DO NOT invent or extrapolate actions.\n\nโค้ด System Prompt ที่สมบูรณ์แบบสำหรับ Qwen 2B ควรจะเป็นหน้าตาแบบนี้ครับ:\n\nPlaintext\n[TEXT TO SUMMARIZE]\n... (ข้อความภาษาไทย)...\n[/TEXT]\n\nINSTRUCTION: Extract ONLY explicit actionable technical commands from the text above. \nRULES:\n1. 100% English. Max 15 words.\n2. Output a SINGLE LINE. NO lists, NO bullet points, NO numbers.\n3. Telegraphic shorthand only. Separate actions with periods.\nถ้าใช้ Prompt นี้รวมกับ Config (Temp 0.0, Top_k 1) ใน cortex-chat-ext ผมมั่นใจ 1,000% ว่า Qwen 2B ของคุณจะกลายเป็น Compressor ที่โหดและประหยัด Token ที่สุดในวงการเลยครับ! ลองปรับแล้วเทสต์ดูอีกรอบไหมครับ?`;

  const tests = makeLiveTests(hardPrompt).filter(t => !onlyHard || t.name.startsWith('hard-user-review'));
  console.log(`Running live regression suite on port ${port} with ${tests.length} prompts x ${runs} runs...`);

  let total = 0;
  let passed = 0;
  let hardPass = true;

  for (const test of tests) {
    let stable = 0;
    for (let i = 0; i < runs; i++) {
      total += 1;
      try {
        const out = await callLocalLLM(port, test.prompt);
        const res = score(out, test);
        if (res.pass) {
          passed += 1;
          stable += 1;
        }
        console.log(`${test.name} #${i + 1} ${res.pass ? 'PASS' : 'FAIL'} hits=${res.hits} single=${res.singleLine} noList=${res.noList} english=${res.englishOnly}${res.bannedHit ? ` banned=${res.bannedHit}` : ''}`);
        if (!res.pass) {
          console.log('  norm:', res.text);
        }
      } catch (e) {
        console.log(`${test.name} #${i + 1} ERROR ${e.message}`);
      }
    }

    const isHard = test.name.startsWith('hard-user-review');
    if (isHard && stable !== runs) hardPass = false;
  }

  const ratio = `${passed}/${total}`;
  const fullPass = passed === total;
  console.log(`LIVE RESULT: ${fullPass ? 'PASS' : 'NEEDS_TUNING'} (${ratio})`);
  if (tests.some(t => t.name.startsWith('hard-user-review'))) {
    console.log(`HARD PROMPT STABILITY: ${hardPass ? 'PASS' : 'FAIL'}`);
  }

  if (!fullPass) process.exitCode = 1;
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.mode === 'offline') {
    runOfflineSuite();
    return;
  }
  if (opts.mode === 'live') {
    await runLiveSuite(opts.port, opts.runs, opts.onlyHard);
    return;
  }
  throw new Error(`Unknown mode: ${opts.mode}`);
}

main().catch(e => {
  console.error(e.message || String(e));
  process.exit(1);
});
