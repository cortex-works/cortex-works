import { useState } from "react";
import { FilterState, IdeKey } from "../types/memory";

// ─────────────────────────────────────────────────────────────────────────────
// IDE badge config
// ─────────────────────────────────────────────────────────────────────────────

const IDE_OPTIONS: { key: IdeKey; label: string; color: string }[] = [
  { key: "vscode",       label: "VS Code",     color: "bg-blue-500/20 text-blue-400 border-blue-500/30 hover:bg-blue-500/30" },
  { key: "cursor",       label: "Cursor",      color: "bg-purple-500/20 text-purple-400 border-purple-500/30 hover:bg-purple-500/30" },
  { key: "claude",       label: "Claude",      color: "bg-amber-500/20 text-amber-400 border-amber-500/30 hover:bg-amber-500/30" },
  { key: "windsurf",     label: "Windsurf",    color: "bg-teal-500/20 text-teal-400 border-teal-500/30 hover:bg-teal-500/30" },
  { key: "antigravity",  label: "Antigravity", color: "bg-rose-500/20 text-rose-400 border-rose-500/30 hover:bg-rose-500/30" },
  { key: "manual",       label: "Manual",      color: "bg-zinc-500/20 text-zinc-400 border-zinc-500/30 hover:bg-zinc-500/30" },
];

// ─────────────────────────────────────────────────────────────────────────────
// Pill button helper
// ─────────────────────────────────────────────────────────────────────────────

function Pill({
  active,
  color,
  onClick,
  children,
}: {
  active: boolean;
  color?: string;
  onClick: () => void;
  children: React.ReactNode;
}) {
  const base =
    "inline-flex items-center gap-1 px-2.5 py-1 rounded-full text-xs border cursor-pointer select-none transition-all duration-100";
  const colorClass = color ?? "bg-zinc-700/40 text-zinc-300 border-zinc-600/40 hover:bg-zinc-600/40";
  const activeClass = active ? "ring-1 ring-offset-0 ring-accent/50 opacity-100" : "opacity-70 hover:opacity-100";

  return (
    <button className={`${base} ${colorClass} ${activeClass}`} onClick={onClick}>
      {active && (
        <span className="w-1.5 h-1.5 rounded-full bg-current animate-pulse" />
      )}
      {children}
    </button>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// FilterBar
// ─────────────────────────────────────────────────────────────────────────────

interface FilterBarProps {
  filter: FilterState;
  onFilterChange: (next: Partial<FilterState>) => void;
  totalCount: number;
  filteredCount: number;
  codebases: string[];
  tags: string[];
}

export default function FilterBar({
  filter,
  onFilterChange,
  totalCount,
  filteredCount,
  codebases,
  tags,
}: FilterBarProps) {
  const [tagsOpen, setTagsOpen] = useState(false);
  const TAGS_PREVIEW = 12;
  const visibleTags = tagsOpen ? tags : tags.slice(0, TAGS_PREVIEW);
  const hiddenCount = tags.length - TAGS_PREVIEW;
  function toggleTag(tag: string) {
    const next = new Set(filter.tags);
    if (next.has(tag)) {
      next.delete(tag);
    } else {
      next.add(tag);
    }
    onFilterChange({ tags: next });
  }

  function clearAll() {
    onFilterChange({
      codebase: null,
      ide: null,
      tags: new Set(),
      query: "",
      startDate: "",
      endDate: "",
    });
  }

  const isFiltered =
    filter.codebase !== null ||
    filter.ide !== null ||
    filter.tags.size > 0 ||
    filter.query !== "" ||
    filter.startDate !== "" ||
    filter.endDate !== "";

  return (
    <div className="border-b border-border bg-surface-1/50 backdrop-blur-sm px-6 py-3 space-y-3 animate-fade-in">
      {/* ── Row 1: search + count ─────────────────────────────────────── */}
      <div className="flex flex-wrap items-center gap-3">
        {/* Search input */}
        <div className="relative flex-1 min-w-[220px] max-w-md">
          <svg
            className="absolute left-2.5 top-1/2 -translate-y-1/2 w-3.5 h-3.5 text-zinc-500"
            viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.8"
          >
            <circle cx="6.5" cy="6.5" r="4.5" />
            <path d="M10.5 10.5l3 3" strokeLinecap="round" />
          </svg>
          <input
            type="text"
            placeholder="Full-text search intent or decision…"
            value={filter.query}
            onChange={(e) => onFilterChange({ query: e.target.value })}
            className="w-full pl-8 pr-3 py-1.5 rounded-md bg-surface-3 border border-border text-[13px] text-zinc-200 placeholder-zinc-600 focus:outline-none focus:border-accent/50 focus:bg-surface-3 transition-colors"
          />
        </div>

        <div className="flex items-center gap-2 rounded-md border border-border bg-surface-3 px-2.5 py-1.5">
          <span className="text-[11px] uppercase tracking-wide text-zinc-600">From</span>
          <input
            type="date"
            value={filter.startDate}
            onChange={(e) => onFilterChange({ startDate: e.target.value })}
            className="bg-transparent text-[12px] text-zinc-200 focus:outline-none"
          />
        </div>

        <div className="flex items-center gap-2 rounded-md border border-border bg-surface-3 px-2.5 py-1.5">
          <span className="text-[11px] uppercase tracking-wide text-zinc-600">To</span>
          <input
            type="date"
            value={filter.endDate}
            onChange={(e) => onFilterChange({ endDate: e.target.value })}
            className="bg-transparent text-[12px] text-zinc-200 focus:outline-none"
          />
        </div>

        {/* Count badge */}
        <span className="text-[12px] text-zinc-500 font-mono whitespace-nowrap">
          {filteredCount} / {totalCount}
        </span>

        {/* Clear button */}
        {isFiltered && (
          <button
            onClick={clearAll}
            className="text-[12px] text-zinc-500 hover:text-zinc-200 underline underline-offset-2 transition-colors"
          >
            Clear filters
          </button>
        )}
      </div>

      {/* ── Row 2: IDE filter pills ───────────────────────────────────── */}
      <div className="flex items-center gap-1.5 flex-wrap">
        <span className="text-[11px] text-zinc-600 uppercase tracking-wide mr-1 shrink-0">
          IDE
        </span>
        {IDE_OPTIONS.map(({ key, label, color }) => (
          <Pill
            key={key}
            active={filter.ide === key}
            color={color}
            onClick={() => onFilterChange({ ide: filter.ide === key ? null : key })}
          >
            {label}
          </Pill>
        ))}
      </div>

      {/* ── Row 3: Codebase pills ─────────────────────────────────────── */}
      <div className="flex items-center gap-1.5 flex-wrap">
        <span className="text-[11px] text-zinc-600 uppercase tracking-wide mr-1 shrink-0">
          Codebase
        </span>
        {codebases.map((name) => (
          <Pill
            key={name}
            active={filter.codebase === name}
            onClick={() =>
              onFilterChange({ codebase: filter.codebase === name ? null : name })
            }
          >
            {name}
          </Pill>
        ))}
      </div>

      {/* ── Row 4: Tag pills (collapsible) ───────────────────────────────── */}
      <div className="flex items-start gap-1.5 flex-wrap">
        <button
          onClick={() => setTagsOpen(v => !v)}
          className="flex items-center gap-1 text-[11px] text-zinc-600 uppercase tracking-wide mr-1 shrink-0 hover:text-zinc-400 transition-colors mt-0.5 select-none"
          title={tagsOpen ? "Collapse tags" : "Expand tags"}
        >
          <svg
            className={`w-2.5 h-2.5 transition-transform duration-150 ${tagsOpen ? "rotate-90" : ""}`}
            viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="2"
          >
            <path d="M3 2l4 3-4 3" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          Tags
          {!tagsOpen && filter.tags.size > 0 && (
            <span className="ml-0.5 text-accent font-mono">·{filter.tags.size}</span>
          )}
        </button>

        {tagsOpen && (
          <>
            {visibleTags.map((tag) => (
              <Pill
                key={tag}
                active={filter.tags.has(tag)}
                onClick={() => toggleTag(tag)}
              >
                #{tag}
              </Pill>
            ))}
            {/* Always show a "collapse" anchor when open */}
            <button
              onClick={() => setTagsOpen(false)}
              className="text-[11px] text-zinc-600 hover:text-zinc-300 transition-colors px-1 py-0.5 underline underline-offset-2"
            >
              collapse
            </button>
          </>
        )}

        {/* When collapsed, show active tag pills so selections stay visible */}
        {!tagsOpen && filter.tags.size > 0 && (
          <>
            {[...filter.tags].map(tag => (
              <Pill
                key={tag}
                active={true}
                onClick={() => toggleTag(tag)}
              >
                #{tag}
              </Pill>
            ))}
          </>
        )}

        {/* Expand hint when collapsed */}
        {!tagsOpen && (
          <button
            onClick={() => setTagsOpen(true)}
            className="text-[11px] text-zinc-600 hover:text-zinc-300 transition-colors px-1 py-0.5"
          >
            {hiddenCount > 0 ? `+${hiddenCount} more…` : tags.length > 0 ? "show…" : ""}
          </button>
        )}
      </div>
    </div>
  );
}
