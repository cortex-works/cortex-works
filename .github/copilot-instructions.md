## MCP Tool Usage Rules ( CortexWorks + CortexScout)

# MCP Usage Guidelines — CortexScout

These rules encode the optimal agent workflow for Cortex Scout tools.
They are hardcoded here so every AI agent working in this repository follows
the same efficient, hallucination-resistant research process.

---

## CortexScout Priority Rules

### 1. Memory Before Search (mandatory — NEVER skip)
- **ALWAYS** call `research_history` BEFORE calling `search_web`, `search_structured`, **or** `scrape_url`
- If a result is returned with similarity score ≥ 0.60, use the cached data directly
  and skip the live fetch entirely **ONLY IF** it passes the cache-quality guard below
- Only proceed to a fresh live search/fetch when `research_history` returns no relevant hit
- This rule applies to EVERY research cycle, including retries and follow-up fetches

**Cache-quality guard (mandatory):**
- **Shortcut — always check `skip_live_fetch` first**: the `research_history` response now includes a machine-readable `skip_live_fetch` boolean per result (alongside a `word_count` field). When `skip_live_fetch: true`, the full guard has already passed server-side and you may use the cached result directly. When `skip_live_fetch: false`, never skip a live fetch regardless of the similarity score.
- If the cached entry indicates `word_count < 50` (or similarly sparse content), treat it as a **low-quality scrape** and DO NOT skip a live fetch.
- If the cached entry contains warnings that imply placeholder/blocked/sparse content (e.g. `placeholder_page`, `short_content`, `content_restricted`, `low_extraction_score`), treat it as **low-quality** and DO NOT skip a live fetch.
- If the cached entry has `entry_type == "search"` (a search-index summary, not a page scrape), **do NOT treat a similarity ≥ 0.60 hit as a reason to skip `scrape_url`**. Search entries carry no per-page `word_count` metadata — always follow up with a fresh `scrape_url` on the top result URL.
- Canonical example: `https://crates.io/crates/{name}` is often JS-rendered and can return a tiny placeholder. For Rust crates, prefer a fresh fetch on `https://docs.rs/crate/{name}/latest` (server-rendered) when cache looks sparse.

### 1a. Dynamic Parameters — Always Tune for the Task (mandatory)
- **`max_chars` controls the TOTAL serialized output payload**, not just the text field.
  Increase it for large pages (e.g. `max_chars: 50000`), decrease for tight token budgets.
- **Agent-tunable parameters** — set these to match your task:
  | Param | Default | When to change |
  |---|---|---|
  | `max_chars` | 10000 | Increase for deep content; decrease for summaries |
  | `snippet_chars` | 120/200 | Increase for detailed research snippets |
  | `max_headings` | 10 | Decrease for summary output |
  | `max_images` | 3 | Increase for image-rich pages |
  | `short_content_threshold` | 50 | Adjust for minimal/sparse pages |
  | `extraction_score_threshold` | 0.4 | Lower for low-quality HTML pages |
  | `placeholder_word_threshold` | 10 | Tune for JS-heavy pages |

### 2. Prefer `web_search_json` Over `web_search` + `web_fetch`
- `search_structured` combines search + pre-scraped content summaries in a **single call**
- Use `search_structured` as the **default first step** for any research task
- Only fall back to `search_web` (without content) when you specifically need raw URLs only
- For private/internal/unlisted tools that won’t be indexed publicly: skip search and go directly to `scrape_url` on the known repo/docs URL (if you have it).
### 2b. `deep_research` — Multi-Hop Synthesis for Open-Ended Questions

Use `deep_research` when a question requires **exploring multiple sources, comparing information, or synthesising a structured report** — not just fetching one page.

**When to call `deep_research` (not `search_structured`):**
- Comparative or evaluative questions: "Which Rust async runtime is fastest for HTTP proxying?"
- Open-ended research where the answer requires reading ≥ 3 sources
- API/library capability surveys, security audits, competitive analysis
- Any question where you would otherwise call `search_structured` + `scrape_url` 3+ times in sequence

**When NOT to call `deep_research`:**
- You have a specific known URL — use `scrape_url` directly
- A single-hop search is sufficient — use `search_structured`
- The question asks about this repo's own code — use `cortex_code_explorer` / `cortex_symbol_analyzer`

**Key parameters:**
| Param | Purpose | Note |
|---|---|---|
| `query` | Research question | Be specific; this drives sub-query expansion |
| `depth` | Search hops (1–3) | Default 1; use 2 for exhaustive multi-level research |
| `max_sources` | Sources scraped per hop | Default 10; reduce for speed |
| `max_chars_per_source` | Chars extracted per source | Default 20 000; reduce to stay token-efficient |
| `relevance_threshold` | Semantic filter aggressiveness | 0.0–1.0; default 0.25 — lower = more content kept |
| `use_proxy` | Route scraping through proxy | Use `true` on large research runs to avoid IP blocks |

**Output fields to inspect:**
- `llm_succeeded: true` — `synthesized_report` is LLM-generated (GPT/local model)
- `llm_succeeded: false` — `synthesized_report` is `heuristic_v1` (extractive fallback — still useful)
- `synthesis_method` — `"openai_chat_completions"` or `"heuristic_v1"`
- `synthesis_model` + `synthesis_endpoint` — which model/endpoint was used (audit trail)
- `sources_scraped` — list of URLs that fed the synthesis
- `warnings[]` — check for proxy blocks, low-confidence scrapes, or rate-limit signals

**LLM backend configuration** (in `~/.cortex-scout/cortex-scout.json`):
```json
{
  "deep_research": {
    "enabled": true,
    "llm_base_url": "http://localhost:1234/v1",
    "llm_api_key": "",
    "llm_model": "lfm2-2.6b",
    "synthesis_enabled": true,
    "synthesis_max_sources": 3,
    "synthesis_max_chars_per_source": 800,
    "synthesis_max_tokens": 1024
  }
}
```
- Set `llm_base_url` to an OpenAI-compatible endpoint: **OpenAI**, **Ollama** (`http://localhost:11434/v1`), or **LM Studio** (`http://localhost:1234/v1`)
- Set `OPENAI_API_KEY` env var (any non-empty value works for local servers)
- If `synthesis_enabled: false` or no LLM is reachable, `deep_research` automatically falls back to `heuristic_v1` — it still returns a multi-source report, just extractive rather than generative

**Workflow rule:** Always call `research_history` first (Rule 1). If memory returns a hit for the same open-ended question, use it. Only call `deep_research` on a cache miss or when the cached entry is stale/low-quality.
### 3. Use `web_fetch` with Noise Reduction for Documentation Pages
- For documentation, article, or tutorial pages always set:
  ```
  output_format: "clean_json"
  strict_relevance: true
  query: "<your specific question>"
  ```
- This strips 100 % of nav/footer/boilerplate and keeps only query-relevant paragraphs
- Token savings are typically 60–80 % compared to raw text output
- If you see `clean_json_truncated` in warnings, increase `max_chars` (the tool clips large pages to prevent output spilling).
- Note: semantic shaving intentionally bypasses when `word_count < 200` (short pages are returned whole).
- **Raw file auto-detection**: when the URL ends in `.md`, `.mdx`, `.rst`, `.txt`, `.csv`, `.toml`, `.yaml`, or `.yml`, `clean_json` mode **automatically skips the HTML extraction pipeline** and returns the raw content directly — no duplicate frontmatter, no noise. The response will contain a `raw_markdown_url` warning. To read a raw GitHub file, prefer `scrape_url(output_format: "text")` for prose or `scrape_url(output_format: "clean_json")` for structured paragraphs.

### 4. Rotate Proxy on First Block Signal (mandatory)
- If `scrape_url` or `search_web` returns **403 / 429 / rate-limit / IP-block**:
  1. Immediately call `proxy_manager` with `action: "grab"`
  2. Retry the failed call with `use_proxy: true`
- Do NOT retry the same call without rotating first; do NOT escalate to `non_robot_search`
  until proxy rotation has also failed

### 4a. Auto-Escalation on Low Confidence (mandatory — no repeat prompt)
- If `scrape_url` returns `confidence < 0.3` OR `extraction_score < 0.4` in the response:
  1. **First**: retry with `quality_mode: "aggressive"` (triggers full CDP browser rendering)
  2. **If still failing**: automatically escalate to `visual_scout` to screenshot the page
  3. **If auth-wall confirmed**: escalate to `human_auth_session` WITHOUT waiting for further
     user instructions — surface the reason and proceed autonomously
- For `extract_structured` / `fetch_then_extract`: if response includes `confidence == 0.0`
  AND `placeholder_page` warning, immediately retry via `non_robot_search` (HITL/CDP)
- **Never** leave the agent stuck on a low-confidence result without attempting escalation

### 5. Structured Extraction — `fetch_then_extract` / `extract_structured`

Use schema-driven extraction when you need a stable JSON shape for downstream agent logic.

- Prefer `fetch_then_extract` for **one-shot** workflows (fetch + extract in the same tool call).
- Use `extract_structured` when you need schema extraction on an already-known URL (agent framework routes through it).
- **`raw_markdown_url` auto-warn**: both `extract_structured` and `fetch_then_extract` automatically inject a warning into `warnings[]` when the URL is a raw `.md`/`.mdx`/`.rst`/`.txt` file — fields will likely return `null` and confidence will be low. Use `web_fetch(output_format: "clean_json")` instead for raw Markdown sources.

Strict mode (default):
- `strict: true` enforces schema shape (no drift):
  - missing array-like fields → `[]`
  - missing scalar fields → `null`
- In strict mode with an explicit schema, metadata keys like `_title` / `_url` are suppressed.

Confidence safety (mandatory):
- `confidence == 0.0` + `placeholder_page` warning fires **only when BOTH of the following are true**:
  1. `word_count < placeholder_word_threshold` (default 10) **or** content has ≤ 1 non-empty line
  2. ≥ `placeholder_empty_ratio` (default 0.9) of **non-array** schema fields are null/empty string
  - **Empty arrays are excluded from condition 2** — `[]` is a valid "no items found" result and is
    never counted as a placeholder signal. A schema with only array fields (`structs`, `modules`, etc.)
    will **never** trigger confidence=0.0 via this path.
  - When fired: the page is an unrendered JS-only shell (e.g. crates.io, npm). Do NOT trust any fields.
    Escalate to CDP/browser rendering or HITL auth tools.
  - When NOT fired: partial extraction is valid — e.g. `structs: [32 items]` + `modules: []` stays
    above 0.0 because `structs` is a non-empty array (no scalar fields to fail the check).
- Tuning: pass `placeholder_word_threshold` (integer) and `placeholder_empty_ratio` (0–1 float) to
  `extract_structured` / `fetch_then_extract` when the defaults cause false positives or false negatives.

Input constraint:
- Don’t point structured extraction at raw `.md` / `.json` / `.txt` unless that’s intentionally your source.
  For docs pages, prefer `web_fetch(output_format="clean_json")` then extract.- If you receive a `raw_markdown_url` warning in the response, switch to `web_fetch` instead.
### 6. `web_crawl` — Use When Sub-Page Discovery Is Needed
- Use `web_crawl` when you know a doc site's index URL but do not know which sub-page
  holds the information you need
- Do NOT assume a single `web_fetch` of the index page is sufficient for large doc sites
- Typical workflow: `web_crawl` to discover links → `web_fetch` on the specific sub-page
- Output is capped at `max_chars` (default 10 000) to prevent workspace storage spill.
  Pass a higher value (e.g. `max_chars: 30000`) when crawling many pages.

### 7. `non_robot_search` — Last Resort Only
- Use ONLY when both direct fetch AND proxy rotation have failed
- Intended for: heavy Cloudflare challenges, CAPTCHA, login walls
- Do NOT use as a first attempt for any site — always try automated methods first
- After a successful HITL session, cookies are saved to `~/.cortex-scout/sessions/{domain}.json` — future `web_fetch` calls to that domain are automatically authenticated

---

## Decision Flow Summary

```
Question / research task
        │
        ▼
research_history ──► hit (≥ 0.60)? ──► cache-quality guard:
        │ miss            │  entry_type=="search"? ──► do NOT skip scrape_url
        │                 │  word_count < 50 or placeholder warnings? ──► do NOT skip
        │                 └──► quality OK? ──► use cached result, STOP
        │
        ├──► open-ended / comparative / multi-source question?
        │         ▼
        │    deep_research (expand → search → scrape → synthesize)
        │      │ llm_succeeded: true  ──► synthesized_report (LLM-generated)
        │      │ llm_succeeded: false ──► synthesized_report (heuristic_v1 fallback)
        │      │ check synthesis_model + synthesis_endpoint in output (audit trail)
        │      STOP
        │
        ▼
search_structured ──► enough content? ──► use it, STOP
        │ need deeper page
        ▼
scrape_url (clean_json + strict_relevance + query)
  │ raw .md/.mdx/.rst/.txt URL? ──► HTML pipeline skipped, raw content returned + raw_markdown_url warning
  │
  │ confidence < 0.3 or extraction_score < 0.4?
  ├──► retry with quality_mode: aggressive (CDP rendering)
  │        │ still low? ──► visual_scout ──► human_auth_session (saves session cookies)
  │
  │ need schema-stable JSON?
  ▼
fetch_then_extract (schema + strict=true)
  │ raw_markdown_url warning? ──► switch to scrape_url(clean_json) instead
  │ confidence == 0.0 + placeholder_page? ──► non_robot_search (no repeat prompt needed)
  │
  │ 403/429/blocked?
  ▼
proxy_manager grab ──► retry scrape_url with use_proxy: true
        │ still blocked?
        ▼
non_robot_search  (LAST RESORT — persists session after login)
```

---

## Tool Quick-Reference

| Tool (MCP name) | When to use | When NOT to use |
|---|---|---|
| `research_history` | **First step**, before every search/fetch | — |
| `deep_research` | Multi-hop topic research — expands query, searches, scrapes, semantically filters; use for open-ended research questions | When you need a specific known URL (use `scrape_url`) or a single-hop search (use `search_structured`) |
| `search_structured` | Initial research (search + content summaries, single call) | When only raw URLs needed |
| `search_web` | Raw URL list only | As substitute for `search_structured` |
| `scrape_url` | Fetching a specific known URL | As primary research step (use `search_structured` instead) |
| `scrape_url` `clean_json` | Documentation / article pages (token-efficient, noise-free) | Raw `.md`/`.txt` files — use `text` or `clean_json` (auto-detected) |
| `scrape_url` `json` | When you need the full structured ScrapeResponse | Large pages without `max_chars` — output will be capped at `max_chars` |
| `crawl_website` | Doc site sub-page link discovery | Single-page fetches |
| `fetch_then_extract` | One-shot fetch + strict schema extraction | When you only need prose; use `scrape_url(clean_json)` instead |
| `extract_structured` | Schema extraction; auto-warns on raw markdown URLs | Raw `.md`/`.json`/`.txt` files — check for `raw_markdown_url` warning |
| `proxy_manager` | After any 403/429/rate-limit error | Proactively without a block signal |
| `visual_scout` | Screenshot a page to check for auth-walls (`auth_risk_score ≥ 0.4`) | General content fetching |
| `human_auth_session` | Full HITL login — persists session cookies for future calls | Before trying `non_robot_search` first |
| `non_robot_search` | CAPTCHA / Cloudflare / login wall (last resort) | Any page automatable via proxy rotation |
