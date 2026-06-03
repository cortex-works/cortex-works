import { useEffect, useState } from "react";
import type { WorkTask, WorkTaskPriority, WorkTaskStatus } from "../../types/work";
import {
  WORK_TASK_PRIORITIES,
  WORK_TASK_STATUSES,
} from "../../types/work";

const STATUS_LABELS: Record<string, string> = {
  backlog: "Backlog",
  todo: "To do",
  in_progress: "In progress",
  review: "In review",
  done: "Done",
  blocked: "Blocked",
};

const PRIORITY_LABELS: Record<string, string> = {
  low: "Low",
  medium: "Medium",
  high: "High",
  urgent: "Urgent",
};

interface TaskDrawerProps {
  task: WorkTask | null;
  mode: "create" | "edit";
  saving?: boolean;
  onClose: () => void;
  onSave: (task: Partial<WorkTask>) => Promise<void> | void;
  onDelete?: (task: WorkTask) => Promise<void> | void;
}

interface DraftState {
  title: string;
  description: string;
  status: WorkTaskStatus | string;
  priority: WorkTaskPriority | string;
  labels: string;
  assignee_agent_id: string;
  acceptance_criteria: string;
}

function fromTask(task: WorkTask | null): DraftState {
  if (!task) {
    return {
      title: "",
      description: "",
      status: "backlog",
      priority: "medium",
      labels: "",
      assignee_agent_id: "",
      acceptance_criteria: "",
    };
  }
  return {
    title: task.title ?? "",
    description: task.description ?? "",
    status: (task.status as WorkTaskStatus) ?? "backlog",
    priority: (task.priority as WorkTaskPriority) ?? "medium",
    labels: (task.labels ?? []).join(", "),
    assignee_agent_id: task.assignee_agent_id ?? "",
    acceptance_criteria: (task.acceptance_criteria ?? []).join("\n"),
  };
}

function parseList(value: string): string[] {
  if (!value.trim()) return [];
  return value
    .split(/[\n,]/g)
    .map((part) => part.trim())
    .filter((part) => part.length > 0);
}

export default function TaskDrawer({ task, mode, saving, onClose, onSave, onDelete }: TaskDrawerProps) {
  const [draft, setDraft] = useState<DraftState>(() => fromTask(task));
  const [error, setError] = useState<string | null>(null);
  const [confirmingDelete, setConfirmingDelete] = useState(false);

  useEffect(() => {
    setDraft(fromTask(task));
    setError(null);
    setConfirmingDelete(false);
  }, [task?.id, mode]);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const open = task !== null;

  async function handleSave() {
    if (!draft.title.trim()) {
      setError("Title is required.");
      return;
    }
    setError(null);
    try {
      await onSave({
        title: draft.title.trim(),
        description: draft.description.trim(),
        status: draft.status,
        priority: draft.priority,
        labels: parseList(draft.labels),
        assignee_agent_id: draft.assignee_agent_id.trim(),
        acceptance_criteria: parseList(draft.acceptance_criteria),
      });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleDelete() {
    if (!task || !onDelete) return;
    if (!confirmingDelete) {
      setConfirmingDelete(true);
      return;
    }
    setError(null);
    try {
      await onDelete(task);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  if (!open) return null;

  const titleText =
    mode === "create" ? "Create task" : task?.task_key ? `Edit ${task.task_key}` : "Edit task";

  return (
    <div
      className="fixed inset-0 z-50 flex items-stretch justify-end bg-black/55 backdrop-blur-sm"
      onClick={onClose}
    >
      <div
        className="relative flex flex-col w-full max-w-md h-full bg-surface-1 border-l border-border shadow-card-hover animate-fade-in overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between px-5 pt-4 pb-3 border-b border-border shrink-0">
          <div className="flex items-center gap-2 min-w-0">
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
              {titleText}
            </span>
            {task?.task_key && (
              <span className="text-[11px] font-mono text-zinc-500 truncate">{task.task_key}</span>
            )}
          </div>
          <button
            onClick={onClose}
            aria-label="Close"
            className="text-zinc-600 hover:text-zinc-200 p-1.5 rounded-lg hover:bg-surface-3 transition-colors"
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round">
              <path d="M18 6 6 18M6 6l12 12" />
            </svg>
          </button>
        </div>

        <div className="flex-1 overflow-y-auto px-5 py-4 space-y-4">
          {error && (
            <div className="rounded-md border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-[12px] text-rose-300">
              {error}
            </div>
          )}

          <label className="block">
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Title</span>
            <input
              value={draft.title}
              autoFocus
              onChange={(e) => setDraft((prev) => ({ ...prev, title: e.target.value }))}
              className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[13px] text-zinc-100 focus:outline-none focus:ring-1 focus:ring-accent/50"
              placeholder="Short, imperative task title"
            />
          </label>

          <label className="block">
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Description</span>
            <textarea
              value={draft.description}
              onChange={(e) => setDraft((prev) => ({ ...prev, description: e.target.value }))}
              rows={5}
              className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12.5px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50 resize-y min-h-[100px]"
              placeholder="Context, goal, links…"
            />
          </label>

          <div className="grid grid-cols-2 gap-3">
            <label className="block">
              <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Status</span>
              <select
                value={draft.status}
                onChange={(e) => setDraft((prev) => ({ ...prev, status: e.target.value }))}
                className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2 py-1.5 text-[12.5px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
              >
                {WORK_TASK_STATUSES.map((status) => (
                  <option key={status} value={status}>
                    {STATUS_LABELS[status] ?? status}
                  </option>
                ))}
              </select>
            </label>
            <label className="block">
              <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Priority</span>
              <select
                value={draft.priority}
                onChange={(e) => setDraft((prev) => ({ ...prev, priority: e.target.value }))}
                className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2 py-1.5 text-[12.5px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
              >
                {WORK_TASK_PRIORITIES.map((priority) => (
                  <option key={priority} value={priority}>
                    {PRIORITY_LABELS[priority] ?? priority}
                  </option>
                ))}
              </select>
            </label>
          </div>

          <label className="block">
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Labels</span>
            <input
              value={draft.labels}
              onChange={(e) => setDraft((prev) => ({ ...prev, labels: e.target.value }))}
              className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12.5px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
              placeholder="frontend, auth, bug"
            />
          </label>

          <label className="block">
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Assignee</span>
            <input
              value={draft.assignee_agent_id}
              onChange={(e) => setDraft((prev) => ({ ...prev, assignee_agent_id: e.target.value }))}
              className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12.5px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
              placeholder="agent id, e.g. ide-vscode"
            />
          </label>

          <label className="block">
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
              Acceptance criteria
            </span>
            <textarea
              value={draft.acceptance_criteria}
              onChange={(e) => setDraft((prev) => ({ ...prev, acceptance_criteria: e.target.value }))}
              rows={4}
              className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12.5px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50 resize-y min-h-[80px]"
              placeholder="One criterion per line or comma-separated"
            />
          </label>
        </div>

        <div className="px-5 py-3 border-t border-border flex items-center justify-between gap-2 shrink-0">
          <div>
            {mode === "edit" && onDelete && task && (
              <button
                onClick={handleDelete}
                disabled={saving}
                className="text-[12px] text-rose-400 hover:text-rose-300 hover:bg-rose-500/10 px-2.5 py-1.5 rounded-md transition-colors disabled:opacity-50"
              >
                {confirmingDelete ? "Click again to confirm" : "Delete"}
              </button>
            )}
          </div>
          <div className="flex items-center gap-2">
            <button
              onClick={onClose}
              disabled={saving}
              className="text-[12px] text-zinc-400 hover:text-zinc-200 hover:bg-surface-3 px-3 py-1.5 rounded-md transition-colors disabled:opacity-50"
            >
              Cancel
            </button>
            <button
              onClick={handleSave}
              disabled={saving}
              className="text-[12px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-3 py-1.5 rounded-md transition-colors disabled:opacity-50"
            >
              {saving ? "Saving…" : mode === "create" ? "Create task" : "Save changes"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
