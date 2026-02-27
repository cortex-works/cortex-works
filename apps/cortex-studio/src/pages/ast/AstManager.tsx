// ── AST Manager — CRUD interface for architecture rules ───────────────────────

import { useMemo, useRef, useEffect, useState } from "react";

// ── Types ─────────────────────────────────────────────────────────────────────

type Category = "Architecture" | "Error Handling" | "Coding Standard" | "DB Schema" | "Testing" | "API Design" | "Security";
type Actor    = "User" | "Agent";

interface Rule {
  id:        number;
  codebase:  string;
  category:  Category;
  title:     string;
  content:   string;
  actor:     Actor;
  model:     string | null;
  updatedAt: string;
}

// ── Mock data ─────────────────────────────────────────────────────────────────

const INITIAL_RULES: Rule[] = [
  { id: 1,  codebase: "CortexAST",   category: "Error Handling",  actor: "Agent",  model: "claude-opus-4",   updatedAt: "4 min ago",   title: "Propagate anyhow errors as structured JSON",               content: "All MCP tool handlers must return errors as `{\"error\": \"<message>\"}` JSON rather than Rust panics. Use `anyhow::Result` and convert with `.map_err(|e| e.to_string())` before serialising." },
  { id: 2,  codebase: "CortexAST",   category: "Architecture",    actor: "Agent",  model: "claude-opus-4",   updatedAt: "31 min ago",  title: "Keep tool handlers stateless — inject deps via AppState", content: "MCP tool handlers must not hold mutable state themselves. All shared resources (DB pool, config, caches) should be injected through an `AppState` Arc passed via axum extension or tauri State<T>." },
  { id: 3,  codebase: "cortex-studio",  category: "Architecture",    actor: "Agent",  model: "gemini-2.5-pro",  updatedAt: "1 hr ago",    title: "Adapter trait must expose health_check() → bool",          content: "Every adapter implementing the `SyncAdapter` trait is required to provide a `health_check() -> bool` method. This is called on daemon start-up and exposed to the dashboard status footer." },
  { id: 4,  codebase: "cortex-studio",  category: "Coding Standard", actor: "User",   model: null,              updatedAt: "2 hrs ago",   title: "All public Rust functions require #[inline] unless async",  content: "To avoid monomorphisation overhead in the daemon hot path, annotate every public free function with `#[inline]`. Async functions are exempt because the future object itself controls inlining." },
  { id: 5,  codebase: "MyDashboard", category: "DB Schema",       actor: "Agent",  model: "claude-opus-4",   updatedAt: "3 hrs ago",   title: "Events table indexed on (project_path, captured_at DESC)", content: "The primary query pattern is `WHERE project_path = ? ORDER BY captured_at DESC LIMIT n`. A composite index on `(project_path, captured_at DESC)` is mandatory and must be created in the first migration." },
  { id: 6,  codebase: "MyDashboard", category: "API Design",      actor: "Agent",  model: "claude-opus-4",   updatedAt: "5 hrs ago",   title: "Paginate all list endpoints with cursor, not offset",       content: "Offset pagination causes row-skip anomalies under concurrent inserts. Use opaque cursor pagination: return `next_cursor` (base64 encoded last-row id + timestamp) with every paginated response." },
  { id: 7,  codebase: "cortex-studio",  category: "Testing",         actor: "Agent",  model: "claude-opus-4",   updatedAt: "6 hrs ago",   title: "Unit tests must cover happy path and one error branch",     content: "Every public function must have at least two tests: one for the success case and one for the primary failure mode. Use `tempfile::TempDir` for file-system tests; never write to home directory." },
  { id: 8,  codebase: "All",         category: "Architecture",    actor: "User",   model: null,              updatedAt: "1 day ago",   title: "Prefer zero-copy slices over String clones in hot paths",   content: "In loops or frequently called code, accept `&str` and `&[u8]` instead of `String`/`Vec<u8>`. Measure with `cargo bench` before and after any change that introduces `.to_string()` or `.clone()` in a critical section." },
  { id: 9,  codebase: "CortexAST",   category: "Security",        actor: "User",   model: null,              updatedAt: "2 days ago",  title: "Sanitise all user-supplied path inputs before fs access",   content: "Call `Path::new(input).canonicalize()` and assert the result is inside the allowed root before any file read/write. Reject inputs containing `..` traversal segments with a 400-level error." },
  { id: 10, codebase: "MyDashboard", category: "Coding Standard", actor: "Agent",  model: "gemini-2.5-pro",  updatedAt: "3 days ago",  title: "React components must export a named + default export",     content: "Always provide both `export function MyPage` and `export default MyPage` in page files. This keeps tree-shaking effective while allowing named imports in tests and lazy-loaded route bundles." },
];

const CODEBASES  = ["All Codebases", "CortexAST", "cortex-studio", "MyDashboard", "All"];
const CATEGORIES: Category[] = ["Architecture", "Error Handling", "Coding Standard", "DB Schema", "Testing", "API Design", "Security"];

// ── Styles ────────────────────────────────────────────────────────────────────

const CATEGORY_STYLE: Record<Category, string> = {
  "Architecture":    "bg-violet-500/15 text-violet-400 border-violet-500/25",
  "Error Handling":  "bg-red-500/15    text-red-400    border-red-500/25",
  "Coding Standard": "bg-sky-500/15    text-sky-400    border-sky-500/25",
  "DB Schema":       "bg-amber-500/15  text-amber-400  border-amber-500/25",
  "Testing":         "bg-emerald-500/15 text-emerald-400 border-emerald-500/25",
  "API Design":      "bg-cyan-500/15   text-cyan-400   border-cyan-500/25",
  "Security":        "bg-rose-500/15   text-rose-400   border-rose-500/25",
};

// ── Icons ─────────────────────────────────────────────────────────────────────

const IconPlus = () => (
  <svg className="w-4 h-4" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
    <path d="M8 3v10M3 8h10" />
  </svg>
);
const IconEdit = () => (
  <svg className="w-3 h-3" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M7.5 2l2.5 2.5-6 6H1.5v-2.5l6-6z" />
  </svg>
);
const IconTrash = () => (
  <svg className="w-3 h-3" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2 3h8M4.5 3V2h3v1M5 5.5v3M7 5.5v3" />
  </svg>
);
const IconChevronDown = () => (
  <svg className="w-3 h-3 text-zinc-600" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2 4.5l4 4 4-4" />
  </svg>
);
const IconExpand = ({ open }: { open: boolean }) => (
  <svg className={`w-3 h-3 transition-transform duration-200 ${open ? "rotate-180" : ""}`} viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
    <path d="M2 4.5l4 4 4-4" />
  </svg>
);
const IconX = () => (
  <svg className="w-3.5 h-3.5" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
    <path d="M2 2l8 8M10 2l-8 8" />
  </svg>
);
const IconBot = () => (
  <svg className="w-2.5 h-2.5" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round">
    <rect x="1" y="3" width="8" height="6" rx="1.5" />
    <path d="M3.5 6h.5M6 6h.5" strokeWidth="1.4" />
    <path d="M5 1v2" />
    <circle cx="5" cy="1" r=".5" fill="currentColor" stroke="none" />
  </svg>
);
const IconUser = () => (
  <svg className="w-2.5 h-2.5" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round">
    <circle cx="5" cy="3" r="1.8" />
    <path d="M1 9c0-1.8 1.8-3 4-3s4 1.2 4 3" />
  </svg>
);

// ── Dropdown ──────────────────────────────────────────────────────────────────

function Dropdown({
  value,
  options,
  onChange,
  placeholder,
}: {
  value:       string;
  options:     string[];
  onChange:    (v: string) => void;
  placeholder: string;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const h = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener("mousedown", h);
    return () => document.removeEventListener("mousedown", h);
  }, []);

  return (
    <div ref={ref} className="relative">
      <button
        onClick={() => setOpen(o => !o)}
        className="flex items-center gap-2 px-3 py-1.5 bg-surface-2 border border-border hover:border-zinc-600 rounded-md text-[12px] text-zinc-300 transition-colors min-w-[150px]"
      >
        <span className="flex-1 text-left truncate">{value || placeholder}</span>
        <IconChevronDown />
      </button>
      {open && (
        <div className="absolute top-full mt-1 left-0 z-30 min-w-full bg-surface-1 border border-border rounded-lg shadow-card-hover py-1 overflow-hidden">
          {options.map(opt => (
            <button
              key={opt}
              onClick={() => { onChange(opt); setOpen(false); }}
              className={`w-full text-left px-3 py-1.5 text-[12px] transition-colors ${
                value === opt
                  ? "text-accent bg-accent-muted"
                  : "text-zinc-400 hover:text-zinc-100 hover:bg-surface-3"
              }`}
            >
              {opt}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

// ── RuleCard ──────────────────────────────────────────────────────────────────

function RuleCard({
  rule,
  onDelete,
  onEdit,
}: {
  rule:     Rule;
  onDelete: (id: number) => void;
  onEdit:   (rule: Rule) => void;
}) {
  const [expanded, setExpanded] = useState(false);
  return (
    <div className="flex flex-col bg-surface-2 border border-border rounded-xl p-4 gap-3 hover:border-zinc-600 transition-colors group shadow-card-hover">
      {/* badges row */}
      <div className="flex items-center gap-2 flex-wrap">
        <span className="text-[10px] font-semibold text-zinc-500 bg-surface-3 border border-border px-2 py-0.5 rounded">
          {rule.codebase}
        </span>
        <span className={`text-[10px] font-semibold px-2 py-0.5 rounded border ${CATEGORY_STYLE[rule.category]}`}>
          {rule.category}
        </span>
      </div>

      {/* title */}
      <h3 className="text-[13px] font-semibold text-zinc-100 leading-snug">
        {rule.title}
      </h3>

      {/* content */}
      <div className="text-[12px] text-zinc-500 leading-relaxed">
        {expanded ? (
          <p>{rule.content}</p>
        ) : (
          <p className="line-clamp-2">{rule.content}</p>
        )}
        <button
          onClick={() => setExpanded(e => !e)}
          className="flex items-center gap-1 mt-1.5 text-[11px] text-zinc-600 hover:text-zinc-400 transition-colors"
        >
          <IconExpand open={expanded} />
          {expanded ? "Collapse" : "Expand"}
        </button>
      </div>

      {/* footer */}
      <div className="flex items-center justify-between pt-1 border-t border-border/50">
        {/* actor meta */}
        <div className="flex items-center gap-1.5">
          <span className={`flex h-4 w-4 items-center justify-center rounded-full border ${
            rule.actor === "User"
              ? "bg-sky-500/15 border-sky-500/30 text-sky-400"
              : "bg-violet-500/15 border-violet-500/30 text-violet-400"
          }`}>
            {rule.actor === "User" ? <IconUser /> : <IconBot />}
          </span>
          <span className="text-[10px] text-zinc-600">
            {rule.actor === "Agent" && rule.model
              ? rule.model
              : "You"}
          </span>
          <span className="text-[10px] text-zinc-700">· {rule.updatedAt}</span>
        </div>

        {/* action buttons */}
        <div className="flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity">
          <button
            onClick={() => onEdit(rule)}
            title="Edit rule"
            className="p-1.5 rounded-md text-zinc-600 hover:text-sky-400 hover:bg-sky-400/10 transition-colors"
          >
            <IconEdit />
          </button>
          <button
            onClick={() => onDelete(rule.id)}
            title="Delete rule"
            className="p-1.5 rounded-md text-zinc-600 hover:text-red-400 hover:bg-red-400/10 transition-colors"
          >
            <IconTrash />
          </button>
        </div>
      </div>
    </div>
  );
}

// ── Rule Modal (add / edit) ───────────────────────────────────────────────────

function RuleModal({
  initial,
  onClose,
  onSave,
}: {
  initial: Partial<Rule> | null;
  onClose: () => void;
  onSave:  (data: Omit<Rule, "id" | "actor" | "model" | "updatedAt">) => void;
}) {
  const isEdit = !!initial?.id;
  const [codebase,  setCodebase]  = useState(initial?.codebase  ?? "");
  const [category,  setCategory]  = useState<Category>(initial?.category ?? "Architecture");
  const [title,     setTitle]     = useState(initial?.title     ?? "");
  const [content,   setContent]   = useState(initial?.content   ?? "");
  const [error,     setError]     = useState<string | null>(null);

  const codebases = CODEBASES.filter(c => c !== "All Codebases");

  const submit = () => {
    if (!title.trim())    { setError("Title is required."); return; }
    if (!content.trim())  { setError("Rule content is required."); return; }
    if (!codebase.trim()) { setError("Codebase is required."); return; }
    onSave({ codebase, category, title: title.trim(), content: content.trim() });
    onClose();
  };

  const fieldClass = (hasError?: boolean) =>
    `w-full bg-surface-2 border ${hasError ? "border-red-500/60" : "border-border hover:border-zinc-600"} rounded-md px-3 py-2 text-[13px] text-zinc-100 placeholder:text-zinc-600 focus:outline-none focus:ring-1 focus:ring-accent transition-colors`;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-sm"
      onClick={e => { if (e.target === e.currentTarget) onClose(); }}
    >
      <div className="w-[560px] max-h-[85vh] flex flex-col bg-surface-1 border border-border rounded-xl shadow-card-hover">
        {/* header */}
        <div className="flex items-center justify-between px-5 py-4 border-b border-border shrink-0">
          <h2 className="text-[14px] font-semibold text-zinc-100">
            {isEdit ? "Edit Rule" : "Add Manual Rule"}
          </h2>
          <button onClick={onClose} className="text-zinc-600 hover:text-zinc-300 transition-colors">
            <IconX />
          </button>
        </div>

        {/* body */}
        <div className="flex-1 overflow-y-auto px-5 py-4 flex flex-col gap-4">
          <div className="grid grid-cols-2 gap-3">
            {/* codebase */}
            <div className="flex flex-col gap-1.5">
              <label className="text-[11px] font-semibold uppercase tracking-wider text-zinc-500">Codebase</label>
              <select
                value={codebase}
                onChange={e => setCodebase(e.target.value)}
                className={fieldClass(!codebase)}
              >
                <option value="">Select…</option>
                {codebases.map(c => <option key={c} value={c}>{c}</option>)}
              </select>
            </div>

            {/* category */}
            <div className="flex flex-col gap-1.5">
              <label className="text-[11px] font-semibold uppercase tracking-wider text-zinc-500">Category</label>
              <select
                value={category}
                onChange={e => setCategory(e.target.value as Category)}
                className={fieldClass()}
              >
                {CATEGORIES.map(c => <option key={c} value={c}>{c}</option>)}
              </select>
            </div>
          </div>

          {/* title */}
          <div className="flex flex-col gap-1.5">
            <label className="text-[11px] font-semibold uppercase tracking-wider text-zinc-500">Rule Title</label>
            <input
              value={title}
              onChange={e => setTitle(e.target.value)}
              placeholder="e.g. Always use Result<T, E> for fallible operations"
              className={fieldClass(!title.trim())}
            />
          </div>

          {/* content */}
          <div className="flex flex-col gap-1.5">
            <label className="text-[11px] font-semibold uppercase tracking-wider text-zinc-500">Rule Content</label>
            <textarea
              value={content}
              onChange={e => setContent(e.target.value)}
              rows={6}
              placeholder="Describe the rule in detail. Be specific — agents will use this verbatim when generating code."
              className={`${fieldClass(!content.trim())} resize-none leading-relaxed`}
            />
          </div>

          {error && <p className="text-[11px] text-red-400">{error}</p>}
        </div>

        {/* footer */}
        <div className="flex justify-end gap-2 px-5 py-3 border-t border-border shrink-0">
          <button onClick={onClose} className="px-3 py-1.5 text-[12px] text-zinc-500 hover:text-zinc-200 transition-colors">
            Cancel
          </button>
          <button
            onClick={submit}
            className="px-4 py-1.5 bg-accent hover:bg-accent-light text-white text-[12px] font-medium rounded-md transition-colors"
          >
            {isEdit ? "Save Changes" : "Add Rule"}
          </button>
        </div>
      </div>
    </div>
  );
}

// ── Page ──────────────────────────────────────────────────────────────────────

export default function AstManagerPage() {
  const [rules,         setRules]         = useState<Rule[]>(INITIAL_RULES);
  const [filterCB,      setFilterCB]      = useState("All Codebases");
  const [filterCat,     setFilterCat]     = useState("All Categories");
  const [modalRule,     setModalRule]     = useState<Partial<Rule> | null | false>(false);
  // false = closed, null = new rule, Rule = editing

  const filtered = useMemo(() => rules.filter(r => {
    const cbMatch  = filterCB  === "All Codebases"  || r.codebase === filterCB;
    const catMatch = filterCat === "All Categories" || r.category === filterCat;
    return cbMatch && catMatch;
  }), [rules, filterCB, filterCat]);

  const deleteRule = (id: number) => setRules(rs => rs.filter(r => r.id !== id));

  const saveRule = (data: Omit<Rule, "id" | "actor" | "model" | "updatedAt">) => {
    if (modalRule && (modalRule as Rule).id) {
      // edit
      setRules(rs => rs.map(r =>
        r.id === (modalRule as Rule).id
          ? { ...r, ...data, updatedAt: "just now" }
          : r
      ));
    } else {
      // add
      setRules(rs => [{
        id:        Date.now(),
        actor:     "User",
        model:     null,
        updatedAt: "just now",
        ...data,
      }, ...rs]);
    }
  };

  return (
    <div className="flex-1 overflow-y-auto px-8 py-7 min-h-0 relative">
      {/* header */}
      <div className="flex items-center justify-between mb-6">
        <div>
          <h1 className="text-xl font-semibold text-zinc-100 tracking-tight">AST Manager</h1>
          <p className="mt-0.5 text-[12px] text-zinc-500">
            {rules.length} rules across {[...new Set(rules.map(r => r.codebase))].length} codebases
          </p>
        </div>
        <div className="flex items-center gap-2">
          {/* codebase filter */}
          <Dropdown
            value={filterCB === "All Codebases" ? "" : filterCB}
            options={CODEBASES}
            onChange={setFilterCB}
            placeholder="All Codebases"
          />
          {/* category filter */}
          <Dropdown
            value={filterCat === "All Categories" ? "" : filterCat}
            options={["All Categories", ...CATEGORIES]}
            onChange={v => setFilterCat(v)}
            placeholder="All Categories"
          />
          {/* clear filters */}
          {(filterCB !== "All Codebases" || filterCat !== "All Categories") && (
            <button
              onClick={() => { setFilterCB("All Codebases"); setFilterCat("All Categories"); }}
              className="text-[11px] text-zinc-600 hover:text-zinc-400 transition-colors px-2"
            >
              Clear
            </button>
          )}
        </div>
      </div>

      {/* count */}
      <p className="text-[11px] text-zinc-700 mb-4 uppercase tracking-wider">
        {filtered.length} rule{filtered.length !== 1 ? "s" : ""} shown
      </p>

      {/* cards grid */}
      {filtered.length === 0 ? (
        <div className="flex flex-col items-center justify-center h-40 text-zinc-700 text-[13px]">
          No rules match the current filters.
        </div>
      ) : (
        <div className="grid grid-cols-2 gap-4 pb-24">
          {filtered.map(rule => (
            <RuleCard
              key={rule.id}
              rule={rule}
              onDelete={deleteRule}
              onEdit={r => setModalRule(r)}
            />
          ))}
        </div>
      )}

      {/* FAB */}
      <button
        onClick={() => setModalRule(null)}
        className="fixed bottom-8 right-8 z-20 flex items-center gap-2 px-4 py-2.5 bg-accent hover:bg-accent-light text-white rounded-full shadow-glow text-[13px] font-medium transition-colors"
      >
        <IconPlus />
        Add Manual Rule
      </button>

      {/* Modal */}
      {modalRule !== false && (
        <RuleModal
          initial={modalRule}
          onClose={() => setModalRule(false)}
          onSave={saveRule}
        />
      )}
    </div>
  );
}
