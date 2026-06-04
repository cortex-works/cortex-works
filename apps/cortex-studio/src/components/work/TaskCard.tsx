import type { WorkTask, WorkTaskPriority, WorkTaskStatus } from "../../types/work";

const PRIORITY_STYLES: Record<string, string> = {
  low: "bg-zinc-500/15 text-zinc-400 border-zinc-500/30",
  medium: "bg-sky-500/15 text-sky-400 border-sky-500/30",
  high: "bg-amber-500/15 text-amber-400 border-amber-500/30",
  urgent: "bg-rose-500/15 text-rose-400 border-rose-500/30",
};

const STATUS_DOT: Record<string, string> = {
  backlog: "bg-zinc-500",
  todo: "bg-sky-500",
  in_progress: "bg-amber-400",
  review: "bg-violet-500",
  done: "bg-emerald-500",
  blocked: "bg-rose-500",
};

function relativeTime(iso?: string | null): string {
  if (!iso) return "—";
  const stamp = new Date(iso).getTime();
  if (Number.isNaN(stamp)) return iso ?? "—";
  const diff = Date.now() - stamp;
  if (diff < 0) return "just now";
  const mins = Math.floor(diff / 60_000);
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days < 30) return `${days}d ago`;
  return new Date(iso).toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

function humanize(value?: string | null): string {
  if (!value) return "—";
  return value
    .replace(/[_-]+/g, " ")
    .replace(/\b\w/g, (char) => char.toUpperCase());
}

interface TaskCardProps {
  task: WorkTask;
  onOpen: (task: WorkTask) => void;
}

export default function TaskCard({ task, onOpen }: TaskCardProps) {
  const priority = (task.priority as WorkTaskPriority) || "medium";
  const priorityClass = PRIORITY_STYLES[priority] ?? PRIORITY_STYLES.medium;
  const statusKey = (task.status as WorkTaskStatus) || "backlog";
  const statusDot = STATUS_DOT[statusKey] ?? "bg-zinc-500";

  return (
    <button
      type="button"
      data-testid={`task-card-${task.task_key || task.id.slice(0, 8)}`}
      onClick={() => onOpen(task)}
      className="w-full text-left rounded-lg border border-border bg-surface-2 hover:border-zinc-600 hover:bg-surface-3 transition-colors px-3 py-2.5 shadow-sm focus:outline-none focus:ring-1 focus:ring-accent/40"
    >
      <div className="flex items-start justify-between gap-2">
        <div className="flex items-center gap-1.5 min-w-0">
          <span className={`w-1.5 h-1.5 rounded-full flex-shrink-0 ${statusDot}`} />
          <span className="text-[10px] font-mono uppercase tracking-widest text-zinc-500 truncate">
            {task.task_key || task.id.slice(0, 8)}
          </span>
        </div>
        <span
          className={`text-[9.5px] font-semibold uppercase tracking-widest px-1.5 py-0.5 rounded border ${priorityClass} shrink-0`}
        >
          {humanize(priority)}
        </span>
      </div>

      <p className="mt-1.5 text-[13px] font-medium text-zinc-100 leading-snug line-clamp-2">
        {task.title || "Untitled task"}
      </p>

      {task.labels && task.labels.length > 0 && (
        <div className="mt-2 flex flex-wrap gap-1">
          {task.labels.slice(0, 4).map((label) => (
            <span
              key={label}
              className="text-[10px] px-1.5 py-0.5 rounded-md bg-surface-3 text-zinc-400 border border-border"
            >
              {label}
            </span>
          ))}
          {task.labels.length > 4 && (
            <span className="text-[10px] text-zinc-600">+{task.labels.length - 4}</span>
          )}
        </div>
      )}

      <div className="mt-2 flex items-center justify-between text-[10.5px] text-zinc-500">
        <span className="truncate">
          {task.assignee_agent_id ? `@${task.assignee_agent_id}` : "Unassigned"}
        </span>
        <span className="font-mono">{relativeTime(task.updated_at)}</span>
      </div>
    </button>
  );
}
