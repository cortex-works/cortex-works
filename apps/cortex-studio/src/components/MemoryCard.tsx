import { useEffect, useRef, useState } from "react";
import { MemoryEntry, IdeKey } from "../types/memory";

// ─────────────────────────────────────────────────────────────────────────────
// SVG icon atoms (added above IDE maps to avoid forward-reference issues)
// ─────────────────────────────────────────────────────────────────────────────

function IconClose() {
  return (
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round">
      <path d="M18 6 6 18M6 6l12 12" />
    </svg>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Small SVG icon atoms
// ─────────────────────────────────────────────────────────────────────────────

function IconEdit() {
  return (
    <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7" />
      <path d="M18.5 2.5A2.121 2.121 0 0 1 21 5l-9 9-4 1 1-4 9-9z" />
    </svg>
  );
}

function IconTrash() {
  return (
    <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <polyline points="3 6 5 6 21 6" />
      <path d="M19 6l-1 14H6L5 6" />
      <path d="M10 11v6M14 11v6" />
      <path d="M9 6V4h6v2" />
    </svg>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// IDE colour maps
// ─────────────────────────────────────────────────────────────────────────────

const IDE_BORDER: Record<IdeKey, string> = {
  vscode:   "border-l-blue-500",
  cursor:   "border-l-purple-500",
  claude:   "border-l-amber-500",
  windsurf: "border-l-teal-500",
  codex:    "border-l-sky-500",
  droid:    "border-l-orange-500",
  gemini:        "border-l-cyan-500",
  antigravity:   "border-l-rose-500",
  manual:        "border-l-zinc-500",
  unknown:  "border-l-zinc-600",
};

const IDE_BADGE: Record<IdeKey, string> = {
  vscode:   "bg-blue-500/15 text-blue-400",
  cursor:   "bg-purple-500/15 text-purple-400",
  claude:   "bg-amber-500/15 text-amber-400",
  windsurf: "bg-teal-500/15 text-teal-400",
  codex:    "bg-sky-500/15 text-sky-400",
  droid:    "bg-orange-500/15 text-orange-400",
  gemini:        "bg-cyan-500/15 text-cyan-400",
  antigravity:   "bg-rose-500/15 text-rose-400",
  manual:        "bg-zinc-500/15 text-zinc-400",
  unknown:  "bg-zinc-600/15 text-zinc-500",
};

const IDE_LABEL: Record<IdeKey, string> = {
  vscode:   "VS Code",
  cursor:   "Cursor",
  claude:   "Claude",
  windsurf: "Windsurf",
  codex:    "Codex",
  droid:    "Factory",
  gemini:        "Gemini",
  antigravity:   "Antigravity",
  manual:        "Manual",
  unknown:  "Unknown",
};

// ─────────────────────────────────────────────────────────────────────────────
// Time helpers
// ─────────────────────────────────────────────────────────────────────────────

function relativeTime(iso: string): string {
  const delta = Date.now() - new Date(iso).getTime();
  const secs  = Math.floor(delta / 1000);
  if (secs < 60)  return `${secs}s ago`;
  const mins = Math.floor(secs / 60);
  if (mins < 60)  return `${mins}m ago`;
  const hrs  = Math.floor(mins / 60);
  if (hrs  < 24)  return `${hrs}h ago`;
  return `${Math.floor(hrs / 24)}d ago`;
}

function absoluteTime(iso: string): string {
  return new Date(iso).toLocaleString("en-US", {
    month: "short", day: "numeric", year: "numeric",
    hour: "numeric", minute: "2-digit",
  });
}

// ─────────────────────────────────────────────────────────────────────────────
// MemoryDetailModal — full transcript popup
// ─────────────────────────────────────────────────────────────────────────────

interface DetailModalProps {
  entry: MemoryEntry;
  ideName: string;
  badge: string;
  isHumanEdited?: boolean;
  onClose: () => void;
  onTagClick?: (tag: string) => void;
}

function MemoryDetailModal({ entry, ideName, badge, isHumanEdited, onClose, onTagClick }: DetailModalProps) {
  const files = entry.files_touched ?? [];

  useEffect(() => {
    function onKey(e: KeyboardEvent) { if (e.key === "Escape") onClose(); }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 backdrop-blur-sm p-4"
      onClick={onClose}
    >
      <div
        className={[
          "relative flex flex-col w-full max-w-2xl max-h-[85vh]",
          "bg-surface-1 border border-border rounded-2xl shadow-card-hover",
          "animate-fade-in overflow-hidden",
        ].join(" ")}
        onClick={e => e.stopPropagation()}
      >
        {/* Header */}
        <div className="flex items-center justify-between px-5 pt-4 pb-3 border-b border-border shrink-0">
          <div className="flex items-center gap-2 min-w-0 flex-wrap">
            <span className={`text-[10px] font-medium px-1.5 py-0.5 rounded font-mono shrink-0 ${badge}`}>
              {ideName}
            </span>
            {entry.is_manual && (
              <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded-md bg-amber-500/15 text-amber-400 border border-amber-500/20 shrink-0">
                📝 Manual
              </span>
            )}
            {isHumanEdited && (
              <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded-md bg-sky-500/15 text-sky-400 border border-sky-500/20 shrink-0">
                ⭐ Edited
              </span>
            )}
            <span className="text-[11px] text-zinc-500 font-mono shrink-0">
              {absoluteTime(entry.timestamp)}
            </span>
            <span className="text-[11px] px-2 py-0.5 rounded-md bg-surface-3 text-zinc-400 border border-border font-mono truncate">
              {entry.codebase}
            </span>
          </div>
          <button
            onClick={onClose}
            className="shrink-0 ml-3 text-zinc-600 hover:text-zinc-300 p-1.5 rounded-lg hover:bg-surface-3 transition-colors"
            aria-label="Close"
          >
            <IconClose />
          </button>
        </div>

        {/* Scrollable body */}
        <div className="flex-1 overflow-y-auto px-5 py-4 space-y-4">
          <section>
            <p className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600 mb-1.5">Intent</p>
            <p className="text-[13px] font-medium text-zinc-100 leading-relaxed whitespace-pre-wrap">
              {entry.intent}
            </p>
          </section>

          <div className="h-px bg-border" />

          <section>
            <p className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600 mb-1.5">Decision</p>
            <p className="text-[12px] text-zinc-300 leading-relaxed whitespace-pre-wrap">
              {entry.decision}
            </p>
          </section>

          {files.length > 0 && (
            <>
              <div className="h-px bg-border" />
              <section>
                <p className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600 mb-1.5">Files touched</p>
                <ul className="space-y-1">
                  {files.map(f => (
                    <li key={f} className="flex items-center gap-2 text-[11px] font-mono text-zinc-400">
                      <span className="text-zinc-700">·</span>
                      <span className="break-all">{f}</span>
                    </li>
                  ))}
                </ul>
              </section>
            </>
          )}

          {entry.tags.length > 0 && (
            <div className="flex flex-wrap gap-2">
              {entry.tags.map(tag => (
                <button
                  key={tag}
                  onClick={() => { onTagClick?.(tag); onClose(); }}
                  className="text-[11px] px-1.5 py-0.5 rounded-md text-accent/70 hover:text-accent hover:bg-accent-muted transition-colors font-mono"
                >
                  #{tag}
                </button>
              ))}
            </div>
          )}

          {(entry.agent_model || entry.machine_name || entry.os_user) && (
            <div className="pt-2 border-t border-border flex flex-wrap gap-x-4 gap-y-1">
              {entry.agent_model && (
                <span className="text-[11px] text-zinc-600 font-mono">
                  model: <span className="text-zinc-400">{entry.agent_model}</span>
                </span>
              )}
              {entry.machine_name && (
                <span className="text-[11px] text-zinc-600 font-mono">
                  machine: <span className="text-zinc-400">{entry.machine_name}</span>
                </span>
              )}
              {entry.os_user && (
                <span className="text-[11px] text-zinc-600 font-mono">
                  user: <span className="text-zinc-400">{entry.os_user}</span>
                </span>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// MemoryCard — compact row, click to open full detail
// ─────────────────────────────────────────────────────────────────────────────

interface MemoryCardProps {
  entry: MemoryEntry;
  onTagClick?: (tag: string) => void;
  onEdit?: (id: string, intent: string, decision: string) => Promise<void>;
  onDelete?: (id: string) => Promise<void>;
  isHumanEdited?: boolean;
}

export default function MemoryCard({
  entry,
  onTagClick,
  onEdit,
  onDelete,
  isHumanEdited,
}: MemoryCardProps) {
  const [detailOpen, setDetailOpen]       = useState(false);
  const [isEditing, setIsEditing]         = useState(false);
  const [draftIntent, setDraftIntent]     = useState("");
  const [draftDecision, setDraftDecision] = useState("");
  const [saving, setSaving]               = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [deleting, setDeleting]           = useState(false);
  const intentRef                         = useRef<HTMLTextAreaElement>(null);

  const border  = IDE_BORDER[entry.ide] ?? "border-l-zinc-600";
  const badge   = IDE_BADGE[entry.ide]  ?? "bg-zinc-600/15 text-zinc-500";
  const ideName = IDE_LABEL[entry.ide]  ?? "Unknown";

  function startEdit(e: React.MouseEvent) {
    e.stopPropagation();
    setDraftIntent(entry.intent);
    setDraftDecision(entry.decision);
    setIsEditing(true);
    setConfirmDelete(false);
    setTimeout(() => intentRef.current?.focus(), 0);
  }

  function cancelEdit() { setIsEditing(false); }

  async function saveEdit() {
    if (!onEdit || !draftIntent.trim() || !draftDecision.trim()) return;
    setSaving(true);
    try {
      await onEdit(entry.id, draftIntent.trim(), draftDecision.trim());
      setIsEditing(false);
    } finally {
      setSaving(false);
    }
  }

  async function doDelete() {
    if (!onDelete) return;
    setDeleting(true);
    try {
      await onDelete(entry.id);
    } finally {
      setDeleting(false);
      setConfirmDelete(false);
    }
  }

  const showActionBtns = !isEditing && !confirmDelete && (onEdit || onDelete);
  const isInteractive  = !isEditing && !confirmDelete;

  return (
    <>
      <article
        onClick={() => { if (isInteractive) setDetailOpen(true); }}
        className={[
          "group flex flex-col gap-1.5 px-4 py-3 rounded-lg",
          "bg-surface-2 border border-l-[3px]",
          "transition-all duration-150 select-text",
          isInteractive
            ? "cursor-pointer hover:bg-surface-3 hover:shadow-card-hover"
            : "cursor-default",
          isEditing
            ? "border-accent/40"
            : confirmDelete
              ? "border-red-500/40"
              : "border-border",
          border,
        ].join(" ")}
      >
        {/* ── Header row ───────────────────────────────────────────────── */}
        <div className="flex items-center gap-3">
          {isEditing ? (
            <textarea
              ref={intentRef}
              rows={3}
              value={draftIntent}
              onChange={e => setDraftIntent(e.target.value)}
              onClick={e => e.stopPropagation()}
              className={[
                "flex-1 resize-none text-[13px] font-medium text-zinc-100 leading-5",
                "bg-surface-3 border border-accent/30 rounded-md px-2.5 py-1.5",
                "focus:outline-none focus:border-accent/60 placeholder:text-zinc-600",
              ].join(" ")}
              placeholder="Intent…"
            />
          ) : (
            <p className="text-[13px] font-medium text-zinc-100 leading-5 truncate flex-1">
              {entry.intent}
            </p>
          )}

          {/* Meta + action buttons — stop propagation so card click isn't triggered */}
          <div
            className="flex items-center gap-1.5 shrink-0"
            onClick={e => e.stopPropagation()}
          >
            <span className={`text-[10px] font-medium px-1.5 py-0.5 rounded font-mono ${badge}`}>
              {ideName}
            </span>
            <span className="text-[11px] text-zinc-600 font-mono whitespace-nowrap">
              {relativeTime(entry.timestamp)}
            </span>

            {showActionBtns && (
              <div className="flex items-center gap-0.5 opacity-0 group-hover:opacity-100 transition-opacity ml-0.5">
                {onEdit && (
                  <button
                    title="Edit entry"
                    onClick={startEdit}
                    className="p-1 rounded text-zinc-600 hover:text-accent hover:bg-accent-muted transition-colors"
                  >
                    <IconEdit />
                  </button>
                )}
                {onDelete && (
                  <button
                    title="Delete entry"
                    onClick={e => { e.stopPropagation(); setConfirmDelete(true); }}
                    className="p-1 rounded text-zinc-600 hover:text-red-400 hover:bg-red-500/10 transition-colors"
                  >
                    <IconTrash />
                  </button>
                )}
              </div>
            )}
          </div>
        </div>

        {/* ── Decision preview — 1 line ─────────────────────────────────── */}
        {isEditing ? (
          <textarea
            rows={4}
            value={draftDecision}
            onChange={e => setDraftDecision(e.target.value)}
            onClick={e => e.stopPropagation()}
            className={[
              "resize-none text-[12px] text-zinc-300 leading-relaxed",
              "bg-surface-3 border border-accent/30 rounded-md px-2.5 py-1.5",
              "focus:outline-none focus:border-accent/60 placeholder:text-zinc-600",
            ].join(" ")}
            placeholder="Decision / approach taken…"
          />
        ) : (
          <p className="text-[12px] text-zinc-500 truncate leading-normal">
            {entry.decision}
          </p>
        )}

        {/* ── Footer: badges + codebase + tags ─────────────────────────── */}
        <div
          className="flex items-center gap-2 flex-wrap"
          onClick={e => e.stopPropagation()}
        >
          {entry.is_manual && (
            <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded-md bg-amber-500/15 text-amber-400 border border-amber-500/20">
              📝 Manual
            </span>
          )}
          {isHumanEdited && (
            <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded-md bg-sky-500/15 text-sky-400 border border-sky-500/20">
              ⭐ Edited
            </span>
          )}
          <span className="text-[11px] px-2 py-0.5 rounded-md bg-surface-4 text-zinc-400 border border-border font-mono">
            {entry.codebase}
          </span>
          {entry.tags.map(tag => (
            <button
              key={tag}
              onClick={() => onTagClick?.(tag)}
              className="text-[11px] px-1.5 py-0.5 rounded-md text-accent/60 hover:text-accent hover:bg-accent-muted transition-colors font-mono"
            >
              #{tag}
            </button>
          ))}
        </div>

        {/* ── Edit save/cancel ─────────────────────────────────────────── */}
        {isEditing && (
          <div
            className="flex items-center gap-2 pt-1 border-t border-border"
            onClick={e => e.stopPropagation()}
          >
            <button
              onClick={saveEdit}
              disabled={saving || !draftIntent.trim() || !draftDecision.trim()}
              className={[
                "text-[12px] font-medium px-3 py-1 rounded-md transition-colors",
                saving
                  ? "bg-accent/30 text-accent/50 cursor-not-allowed"
                  : "bg-accent text-white hover:bg-accent/80",
              ].join(" ")}
            >
              {saving ? "Saving…" : "Save"}
            </button>
            <button
              onClick={cancelEdit}
              disabled={saving}
              className="text-[12px] text-zinc-500 hover:text-zinc-300 px-2 py-1 rounded-md hover:bg-surface-3 transition-colors"
            >
              Cancel
            </button>
          </div>
        )}

        {/* ── Delete confirmation ───────────────────────────────────────── */}
        {confirmDelete && (
          <div
            className="flex items-center gap-3 pt-1.5 border-t border-red-500/20"
            onClick={e => e.stopPropagation()}
          >
            <span className="text-[12px] text-red-400 flex-1">Delete this memory entry?</span>
            <button
              onClick={doDelete}
              disabled={deleting}
              className="text-[12px] font-medium px-3 py-1 rounded-md bg-red-500/20 text-red-400 hover:bg-red-500/30 border border-red-500/30 transition-colors"
            >
              {deleting ? "Deleting…" : "Delete"}
            </button>
            <button
              onClick={() => setConfirmDelete(false)}
              disabled={deleting}
              className="text-[12px] text-zinc-500 hover:text-zinc-300 px-2 py-1 rounded-md hover:bg-surface-3 transition-colors"
            >
              Cancel
            </button>
          </div>
        )}
      </article>

      {/* ── Full detail modal ─────────────────────────────────────────────── */}
      {detailOpen && (
        <MemoryDetailModal
          entry={entry}
          ideName={ideName}
          badge={badge}
          isHumanEdited={isHumanEdited}
          onClose={() => setDetailOpen(false)}
          onTagClick={onTagClick}
        />
      )}
    </>
  );
}

