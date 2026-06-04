// ── AST Manager — CRUD interface for architecture rules ───────────────────────

import { useMemo, useRef, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

// ── Types ─────────────────────────────────────────────────────────────────────

type Category = "Architecture" | "Error Handling" | "Coding Standard" | "DB Schema" | "Testing" | "API Design" | "Security";
type Actor    = "User" | "Agent";

interface Rule {
  id:        string;
  codebase:  string;
  category:  Category;
  title:     string;
  content:   string;
  actor:     Actor;
  model:     string | null;
  updatedAt: string;
}

interface AgentRuleRow {
  id: string;
  scope: string;
  rule: string;
  ts: string;
}

interface SeedAgentRulesResult {
  created: number;
  updated: number;
}

function scopeToCodebase(scope: string): string {
  if (!scope) return "All";
  if (scope.includes("/")) {
    const parts = scope.split("/").filter(Boolean);
    return parts[parts.length - 1] ?? "All";
  }
  return scope;
}

function detectCategory(scope: string, text: string): Category {
  const src = `${scope} ${text}`.toLowerCase();
  if (src.includes("error") || src.includes("panic")) return "Error Handling";
  if (src.includes("test")) return "Testing";
  if (src.includes("schema") || src.includes("table") || src.includes("db")) return "DB Schema";
  if (src.includes("api") || src.includes("endpoint")) return "API Design";
  if (src.includes("security") || src.includes("auth") || src.includes("sanitize")) return "Security";
  if (src.includes("style") || src.includes("lint") || src.includes("standard")) return "Coding Standard";
  return "Architecture";
}

function toRelative(ts: string): string {
  const parsed = Date.parse(ts);
  if (Number.isNaN(parsed)) return "unknown";
  const diff = Date.now() - parsed;
  if (diff < 60_000) return "just now";
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)} min ago`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)} hr ago`;
  return `${Math.floor(diff / 86_400_000)} day ago`;
}

function mapAgentRule(row: AgentRuleRow): Rule {
  const lines = row.rule
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  const title = lines[0] ?? "Untitled rule";
  const content = lines.length > 1 ? lines.slice(1).join(" ") : row.rule;
  return {
    id: row.id,
    codebase: scopeToCodebase(row.scope),
    category: detectCategory(row.scope, row.rule),
    title,
    content,
    actor: "User",
    model: null,
    updatedAt: toRelative(row.ts),
  };
}

const INITIAL_RULES: Rule[] = [];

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
  onDelete: (id: string) => void;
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
  codebases,
  onClose,
  onSave,
}: {
  initial: Partial<Rule> | null;
  codebases: string[];
  onClose: () => void;
  onSave:  (data: Omit<Rule, "id" | "actor" | "model" | "updatedAt">) => void;
}) {
  const isEdit = !!initial?.id;
  const [codebase,  setCodebase]  = useState(initial?.codebase  ?? "");
  const [category,  setCategory]  = useState<Category>(initial?.category ?? "Architecture");
  const [title,     setTitle]     = useState(initial?.title     ?? "");
  const [content,   setContent]   = useState(initial?.content   ?? "");
  const [error,     setError]     = useState<string | null>(null);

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
  const [notice,        setNotice]        = useState<string>("");
  // false = closed, null = new rule, Rule = editing

  const reloadRules = useMemo(() => {
    return () => {
      invoke<AgentRuleRow[]>("list_agent_rules")
        .then((rows) => {
          setRules((rows ?? []).map(mapAgentRule).reverse());
        })
        .catch(() => {
          setRules([]);
        });
    };
  }, []);

  useEffect(() => {
    reloadRules();
  }, [reloadRules]);

  const codebaseOptions = useMemo(
    () => ["All Codebases", ...Array.from(new Set(rules.map((r) => r.codebase))).sort()],
    [rules]
  );

  const filtered = useMemo(() => rules.filter(r => {
    const cbMatch  = filterCB  === "All Codebases"  || r.codebase === filterCB;
    const catMatch = filterCat === "All Categories" || r.category === filterCat;
    return cbMatch && catMatch;
  }), [rules, filterCB, filterCat]);

  const deleteRule = (id: string) => {
    setRules(rs => rs.filter(r => r.id !== id));
    invoke("delete_agent_rule", { id }).catch(() => {
      // no-op: UI remains responsive even if backend delete fails
    });
  };

  const saveRule = (data: Omit<Rule, "id" | "actor" | "model" | "updatedAt">) => {
    if (modalRule && (modalRule as Rule).id) {
      const currentId = (modalRule as Rule).id;
      setRules(rs => rs.map(r =>
        r.id === currentId
          ? { ...r, ...data, updatedAt: "just now" }
          : r
      ));
      invoke<AgentRuleRow>("update_agent_rule", {
        id: currentId,
        scope: data.codebase,
        rule: `${data.title}\n${data.content}`,
      }).then((updated) => {
        setRules(rs => rs.map(r => r.id === currentId ? mapAgentRule(updated) : r));
        setNotice("Rule updated.");
      }).catch(() => {
        setNotice("Rule updated locally, but backend save failed.");
      });
    } else {
      const tempId = `tmp-${Date.now()}`;
      setRules(rs => [{
        id:        tempId,
        actor:     "User",
        model:     null,
        updatedAt: "just now",
        ...data,
      }, ...rs]);
      invoke<AgentRuleRow>("create_agent_rule", {
        scope: data.codebase,
        rule: `${data.title}\n${data.content}`,
      }).then((created) => {
        setRules(rs => {
          const filtered = rs.filter(r => r.id !== tempId);
          return [mapAgentRule(created), ...filtered];
        });
        setNotice("Rule created.");
      }).catch(() => {
        setNotice("Rule created locally, but backend save failed.");
      });
    }
  };

  const seedRules = async () => {
    try {
      const result = await invoke<SeedAgentRulesResult>("seed_multilingual_agent_rules");
      reloadRules();
      setNotice(`Seeded multilingual defaults: ${result.created} created, ${result.updated} updated.`);
    } catch (error) {
      setNotice(`Seed failed: ${String(error)}`);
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
          {notice && (
            <p className="mt-1 text-[11px] text-zinc-500">{notice}</p>
          )}
        </div>
        <div className="flex items-center gap-2">
          <button
            onClick={() => void seedRules()}
            className="px-3 py-1.5 rounded-md border border-border bg-surface-2 text-[12px] text-zinc-300 hover:bg-surface-3 transition-colors"
          >
            Seed Multilingual Rules
          </button>
          {/* codebase filter */}
          <Dropdown
            value={filterCB === "All Codebases" ? "" : filterCB}
              options={codebaseOptions}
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
          codebases={codebaseOptions.filter(c => c !== "All Codebases")}
          onClose={() => setModalRule(false)}
          onSave={saveRule}
        />
      )}
    </div>
  );
}
