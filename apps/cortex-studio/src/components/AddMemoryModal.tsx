import { useEffect, useRef, useState } from "react";

// ─────────────────────────────────────────────────────────────────────────────
// Constants
// ─────────────────────────────────────────────────────────────────────────────

const API = "http://127.0.0.1:47474";

/** Format a Date to "YYYY-MM-DDTHH:MM" for <input type="datetime-local">. */
function toLocalDatetimeValue(d: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

// ─────────────────────────────────────────────────────────────────────────────
// Props
// ─────────────────────────────────────────────────────────────────────────────

interface AddMemoryModalProps {
  /** Known codebase names to show as suggestions. */
  codebases: string[];
  /** Called after the POST succeeds. SSE delivers the entry; parent just closes modal. */
  onSuccess: () => void;
  onClose: () => void;
}

// ─────────────────────────────────────────────────────────────────────────────
// Form state
// ─────────────────────────────────────────────────────────────────────────────

interface FormState {
  intent:    string;
  decision:  string;
  timestamp: string;  // datetime-local string
  codebase:  string;
  tags:      string;  // comma-separated raw input
}

// ─────────────────────────────────────────────────────────────────────────────
// AddMemoryModal
// ─────────────────────────────────────────────────────────────────────────────

export default function AddMemoryModal({ codebases, onSuccess, onClose }: AddMemoryModalProps) {
  const [form, setForm]     = useState<FormState>({
    intent:    "",
    decision:  "",
    timestamp: toLocalDatetimeValue(new Date()),
    codebase:  codebases[0] ?? "",
    tags:      "",
  });
  const [submitting, setSubmitting] = useState(false);
  const [error, setError]           = useState<string | null>(null);
  const intentRef                   = useRef<HTMLTextAreaElement>(null);

  // Focus intent field on mount.
  useEffect(() => intentRef.current?.focus(), []);

  // Close on Escape.
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  function patch(field: keyof FormState, value: string) {
    setForm(prev => ({ ...prev, [field]: value }));
    setError(null);
  }

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!form.intent.trim())   { setError("Intent is required."); return; }
    if (!form.decision.trim()) { setError("Decision is required."); return; }

    const tags = form.tags
      .split(",")
      .map(t => t.trim())
      .filter(Boolean);

    // Convert "datetime-local" string to ISO-8601 UTC.
    let isoTimestamp: string | undefined;
    if (form.timestamp) {
      const parsed = new Date(form.timestamp);
      if (!isNaN(parsed.getTime())) isoTimestamp = parsed.toISOString();
    }

    setSubmitting(true);
    setError(null);

    try {
      const res = await fetch(`${API}/api/memory/manual`, {
        method:  "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          intent:       form.intent.trim(),
          decision:     form.decision.trim(),
          project_path: form.codebase.trim() || "Unknown Project",
          tags,
          ...(isoTimestamp ? { timestamp: isoTimestamp } : {}),
        }),
      });

      if (!res.ok) {
        const text = await res.text().catch(() => res.statusText);
        setError(`Server error: ${text}`);
        return;
      }

      onSuccess();
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to reach daemon.");
    } finally {
      setSubmitting(false);
    }
  }

  // ── Render ──────────────────────────────────────────────────────────────

  const inputCls = [
    "w-full bg-surface-3 border border-border rounded-lg px-3 py-2",
    "text-[13px] text-zinc-200 placeholder:text-zinc-600",
    "focus:outline-none focus:border-accent/60 focus:ring-1 focus:ring-accent/20",
    "transition-colors",
  ].join(" ");

  const labelCls = "text-[11px] font-semibold uppercase tracking-widest text-zinc-500 mb-1 block";

  return (
    /* ── Backdrop ── */
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-sm"
      onClick={onClose}
    >
      {/* ── Panel ── */}
      <div
        className={[
          "relative w-full max-w-lg mx-4",
          "bg-surface-1 border border-border rounded-2xl shadow-card-hover",
          "animate-fade-in",
        ].join(" ")}
        onClick={e => e.stopPropagation()}
      >
        {/* Header */}
        <div className="flex items-center justify-between px-5 pt-5 pb-4 border-b border-border">
          <div>
            <h2 className="text-[15px] font-semibold text-zinc-100">Add Manual Memory</h2>
            <p className="text-[12px] text-zinc-500 mt-0.5">
              Manually record an AI decision into the memory journal.
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="text-zinc-600 hover:text-zinc-300 p-1.5 rounded-lg hover:bg-surface-3 transition-colors"
            aria-label="Close"
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round">
              <path d="M18 6 6 18M6 6l12 12" />
            </svg>
          </button>
        </div>

        {/* Form body */}
        <form onSubmit={handleSubmit} className="px-5 py-4 space-y-4">
          {/* Intent */}
          <div>
            <label className={labelCls}>
              Intent <span className="text-accent normal-case tracking-normal font-normal ml-0.5">*</span>
            </label>
            <textarea
              ref={intentRef}
              rows={3}
              value={form.intent}
              onChange={e => patch("intent", e.target.value)}
              placeholder="What were you trying to accomplish?"
              className={`${inputCls} resize-none`}
            />
          </div>

          {/* Decision */}
          <div>
            <label className={labelCls}>
              Decision <span className="text-accent normal-case tracking-normal font-normal ml-0.5">*</span>
            </label>
            <textarea
              rows={4}
              value={form.decision}
              onChange={e => patch("decision", e.target.value)}
              placeholder="Approach / solution / outcome…"
              className={`${inputCls} resize-none`}
            />
          </div>

          {/* 2-col row: Timestamp + Codebase */}
          <div className="grid grid-cols-2 gap-3">
            <div>
              <label className={labelCls}>Timestamp</label>
              <input
                type="datetime-local"
                value={form.timestamp}
                onChange={e => patch("timestamp", e.target.value)}
                className={`${inputCls} [color-scheme:dark]`}
              />
              <p className="text-[10px] text-zinc-600 mt-1">
                Backdate to sort into the correct day.
              </p>
            </div>
            <div>
              <label className={labelCls}>Project / Codebase</label>
              <input
                type="text"
                list="codebase-list"
                value={form.codebase}
                onChange={e => patch("codebase", e.target.value)}
                placeholder="my-project"
                className={inputCls}
              />
              <datalist id="codebase-list">
                {codebases.map(cb => <option key={cb} value={cb} />)}
              </datalist>
            </div>
          </div>

          {/* Tags */}
          <div>
            <label className={labelCls}>Tags</label>
            <input
              type="text"
              value={form.tags}
              onChange={e => patch("tags", e.target.value)}
              placeholder="refactor, bugfix, auth  (comma-separated)"
              className={inputCls}
            />
          </div>

          {/* Error banner */}
          {error && (
            <p className="text-[12px] text-red-400 bg-red-500/10 border border-red-500/20 rounded-lg px-3 py-2">
              {error}
            </p>
          )}

          {/* Submit row */}
          <div className="flex items-center justify-end gap-2 pt-1 border-t border-border">
            <button
              type="button"
              onClick={onClose}
              className="text-[13px] text-zinc-500 hover:text-zinc-300 px-4 py-2 rounded-lg hover:bg-surface-3 transition-colors"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={submitting}
              className={[
                "text-[13px] font-medium px-4 py-2 rounded-lg transition-colors",
                submitting
                  ? "bg-accent/30 text-accent/50 cursor-not-allowed"
                  : "bg-accent text-white hover:bg-accent/80",
              ].join(" ")}
            >
              {submitting ? "Saving…" : "Save Memory"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
