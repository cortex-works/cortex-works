import { useCallback, useEffect, useState } from "react";
import type {
  WorkAttachment,
  WorkComment,
  WorkEvent,
  WorkLink,
  WorkTask,
  WorkTaskPriority,
  WorkTaskStatus,
} from "../../types/work";
import {
  WORK_TASK_PRIORITIES,
  WORK_TASK_STATUSES,
} from "../../types/work";
import {
  listTaskComments,
  createTaskComment,
  listTaskLinks,
  createTaskLink,
  listTaskAttachments,
  createTaskAttachment,
  listProjectActivity,
} from "../../lib/workApi";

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

type DrawerTab = "details" | "comments" | "links" | "attachments" | "activity";

const DRAWER_TAB_LABELS: Record<DrawerTab, string> = {
  details: "Details",
  comments: "Comments",
  links: "Links",
  attachments: "Attachments",
  activity: "Activity",
};

interface TaskDrawerProps {
  task: WorkTask | null;
  mode: "create" | "edit";
  open?: boolean;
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

export default function TaskDrawer({ task, mode, open: openProp, saving, onClose, onSave, onDelete }: TaskDrawerProps) {
  const [draft, setDraft] = useState<DraftState>(() => fromTask(task));
  const [error, setError] = useState<string | null>(null);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [activeTab, setActiveTab] = useState<DrawerTab>("details");

  // Comment/Link/Attachment/Activity state
  const [comments, setComments] = useState<WorkComment[]>([]);
  const [links, setLinks] = useState<WorkLink[]>([]);
  const [attachments, setAttachments] = useState<WorkAttachment[]>([]);
  const [taskActivity, setTaskActivity] = useState<WorkEvent[]>([]);
  const [tabLoading, setTabLoading] = useState(false);

  // Comment form
  const [newComment, setNewComment] = useState("");
  // Link form
  const [newLinkTargetType, setNewLinkTargetType] = useState("");
  const [newLinkTargetId, setNewLinkTargetId] = useState("");
  const [newLinkRelation, setNewLinkRelation] = useState("");
  const [newLinkTargetUri, setNewLinkTargetUri] = useState("");
  // Attachment form
  const [newAttName, setNewAttName] = useState("");
  const [newAttContentType, setNewAttContentType] = useState("");
  const [newAttUri, setNewAttUri] = useState("");

  useEffect(() => {
    setDraft(fromTask(task));
    setError(null);
    setConfirmingDelete(false);
    setActiveTab("details");
    setComments([]);
    setLinks([]);
    setAttachments([]);
    setTaskActivity([]);
  }, [task?.id, mode]);

  const loadTabData = useCallback(async () => {
    if (!task?.id || mode === "create") return;
    setTabLoading(true);
    try {
      if (activeTab === "comments") {
        const res = await listTaskComments(task.id, { limit: 100 });
        setComments((res.items ?? []) as WorkComment[]);
      } else if (activeTab === "links") {
        const res = await listTaskLinks(task.id, { limit: 100 });
        setLinks((res.items ?? []) as WorkLink[]);
      } else if (activeTab === "attachments") {
        const res = await listTaskAttachments(task.id, { limit: 100 });
        setAttachments((res.items ?? []) as WorkAttachment[]);
      } else if (activeTab === "activity" && task.project_id) {
        const res = await listProjectActivity(task.project_id, 50);
        const allEvents = (res.items ?? []) as WorkEvent[];
        setTaskActivity(
          allEvents.filter(
            (e) => e.entity_type === "task" && e.entity_id === task.id,
          ),
        );
      }
    } catch {
      // silently ignore tab load errors
    } finally {
      setTabLoading(false);
    }
  }, [task?.id, task?.project_id, mode, activeTab]);

  useEffect(() => {
    void loadTabData();
  }, [loadTabData]);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const open = openProp ?? (task !== null);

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

  async function handleAddComment() {
    if (!task?.id || !newComment.trim()) return;
    try {
      await createTaskComment(task.id, { body: newComment.trim() });
      setNewComment("");
      void loadTabData();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleAddLink() {
    if (!task?.id) return;
    try {
      const item: Partial<WorkLink> = {
        relation: newLinkRelation.trim() || undefined,
      };
      if (newLinkTargetUri.trim()) {
        item.target_uri = newLinkTargetUri.trim();
      } else if (newLinkTargetType.trim() && newLinkTargetId.trim()) {
        item.target_type = newLinkTargetType.trim();
        item.target_id = newLinkTargetId.trim();
      } else {
        setError("Provide either a target URI or target type + target ID.");
        return;
      }
      await createTaskLink(task.id, item);
      setNewLinkTargetType("");
      setNewLinkTargetId("");
      setNewLinkRelation("");
      setNewLinkTargetUri("");
      void loadTabData();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleAddAttachment() {
    if (!task?.id || !newAttName.trim()) return;
    try {
      await createTaskAttachment(task.id, {
        name: newAttName.trim(),
        content_type: newAttContentType.trim() || undefined,
        storage_uri: newAttUri.trim() || undefined,
      });
      setNewAttName("");
      setNewAttContentType("");
      setNewAttUri("");
      void loadTabData();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  if (!open) return null;

  const titleText =
    mode === "create" ? "Create task" : task?.task_key ? `Edit ${task.task_key}` : "Edit task";

  const isEdit = mode === "edit";

  return (
    <div
      data-testid="task-drawer"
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

        {/* Tabs (only in edit mode) */}
        {isEdit && (
          <div className="px-5 pt-2 flex items-center gap-1 border-b border-border shrink-0">
            {(Object.keys(DRAWER_TAB_LABELS) as DrawerTab[]).map((key) => (
              <button
                key={key}
                onClick={() => setActiveTab(key)}
                data-testid={`drawer-tab-${key}`}
                className={[
                  "px-2.5 py-1.5 text-[11px] font-medium transition-colors border-b-2 -mb-px",
                  activeTab === key
                    ? "text-accent border-accent"
                    : "text-zinc-500 hover:text-zinc-200 border-transparent",
                ].join(" ")}
              >
                {DRAWER_TAB_LABELS[key]}
              </button>
            ))}
          </div>
        )}

        {/* Error bar */}
        {error && (
          <div className="mx-5 mt-3 rounded-md border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-[12px] text-rose-300 shrink-0">
            {error}
          </div>
        )}

        {/* Details tab (always visible in create mode, or when activeTab === "details") */}
        {(!isEdit || activeTab === "details") && (
          <div className="flex-1 overflow-y-auto px-5 py-4 space-y-4">
            <label className="block">
              <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Title</span>
              <input
                value={draft.title}
                autoFocus
                onChange={(e) => setDraft((prev) => ({ ...prev, title: e.target.value }))}
                data-testid="input-task-title"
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
                data-testid="input-task-description"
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
                  data-testid="select-task-status"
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
                  data-testid="select-task-priority"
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
                data-testid="input-task-labels"
                className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12.5px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
                placeholder="frontend, auth, bug"
              />
            </label>

            <label className="block">
              <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Assignee</span>
              <input
                value={draft.assignee_agent_id}
                onChange={(e) => setDraft((prev) => ({ ...prev, assignee_agent_id: e.target.value }))}
                data-testid="input-task-assignee"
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
                data-testid="input-task-acceptance"
                className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12.5px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50 resize-y min-h-[80px]"
                placeholder="One criterion per line or comma-separated"
              />
            </label>
          </div>
        )}

        {/* Comments tab */}
        {isEdit && activeTab === "comments" && (
          <div className="flex-1 overflow-y-auto px-5 py-4 space-y-3">
            {tabLoading && <p className="text-[12px] text-zinc-500">Loading…</p>}
            {!tabLoading && comments.length === 0 && (
              <p className="text-[12px] text-zinc-500">No comments yet.</p>
            )}
            {comments.map((c) => (
              <div key={c.id} className="rounded-md border border-border bg-surface-2 px-3 py-2">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[10px] font-mono text-zinc-500">
                    {c.actor?.id ?? "system"}
                  </span>
                  <span className="text-[10px] text-zinc-600 font-mono">
                    {relativeTime(c.created_at)}
                  </span>
                </div>
                <p className="text-[12px] text-zinc-200 mt-1 whitespace-pre-wrap">{c.body}</p>
              </div>
            ))}
            <div className="pt-2 border-t border-border space-y-2">
              <textarea
                value={newComment}
                onChange={(e) => setNewComment(e.target.value)}
                rows={2}
                placeholder="Add a comment…"
                data-testid="input-comment"
                className="w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50 resize-y min-h-[50px]"
              />
              <button
                onClick={handleAddComment}
                disabled={!newComment.trim()}
                data-testid="btn-add-comment"
                className="text-[11px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-2.5 py-1 rounded-md transition-colors disabled:opacity-50"
              >
                Add comment
              </button>
            </div>
          </div>
        )}

        {/* Links tab */}
        {isEdit && activeTab === "links" && (
          <div className="flex-1 overflow-y-auto px-5 py-4 space-y-3">
            {tabLoading && <p className="text-[12px] text-zinc-500">Loading…</p>}
            {!tabLoading && links.length === 0 && (
              <p className="text-[12px] text-zinc-500">No links yet.</p>
            )}
            {links.map((l) => (
              <div key={l.id} className="rounded-md border border-border bg-surface-2 px-3 py-2">
                <div className="flex items-center gap-2">
                  <span className="text-[10px] font-mono text-zinc-500">
                    {l.target_type || "uri"}:{l.target_id || l.target_uri || "?"}
                  </span>
                  {l.relation && (
                    <span className="text-[10px] px-1.5 py-0.5 rounded bg-surface-3 text-zinc-400 border border-border">
                      {l.relation}
                    </span>
                  )}
                </div>
                <span className="text-[10px] text-zinc-600 font-mono">
                  {relativeTime(l.created_at)}
                </span>
              </div>
            ))}
            <div className="pt-2 border-t border-border space-y-2">
              <p className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
                Add link
              </p>
              <input
                value={newLinkTargetUri}
                onChange={(e) => setNewLinkTargetUri(e.target.value)}
                placeholder="Target URI (e.g. https://…)"
                data-testid="input-link-uri"
                className="w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
              />
              <div className="flex items-center gap-2">
                <span className="text-[10px] text-zinc-600">— or —</span>
              </div>
              <div className="grid grid-cols-2 gap-2">
                <input
                  value={newLinkTargetType}
                  onChange={(e) => setNewLinkTargetType(e.target.value)}
                  placeholder="target type"
                  data-testid="input-link-target-type"
                  className="rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
                />
                <input
                  value={newLinkTargetId}
                  onChange={(e) => setNewLinkTargetId(e.target.value)}
                  placeholder="target id"
                  data-testid="input-link-target-id"
                  className="rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
                />
              </div>
              <input
                value={newLinkRelation}
                onChange={(e) => setNewLinkRelation(e.target.value)}
                placeholder="relation (optional)"
                data-testid="input-link-relation"
                className="w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
              />
              <button
                onClick={handleAddLink}
                data-testid="btn-add-link"
                className="text-[11px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-2.5 py-1 rounded-md transition-colors"
              >
                Add link
              </button>
            </div>
          </div>
        )}

        {/* Attachments tab */}
        {isEdit && activeTab === "attachments" && (
          <div className="flex-1 overflow-y-auto px-5 py-4 space-y-3">
            {tabLoading && <p className="text-[12px] text-zinc-500">Loading…</p>}
            {!tabLoading && attachments.length === 0 && (
              <p className="text-[12px] text-zinc-500">No attachments yet.</p>
            )}
            {attachments.map((a) => (
              <div key={a.id} className="rounded-md border border-border bg-surface-2 px-3 py-2">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[12px] text-zinc-200 truncate">{a.name}</span>
                  {a.content_type && (
                    <span className="text-[10px] font-mono text-zinc-500">{a.content_type}</span>
                  )}
                </div>
                <div className="flex items-center gap-2 mt-0.5">
                  {a.storage_uri && (
                    <span className="text-[10px] text-zinc-600 font-mono truncate">{a.storage_uri}</span>
                  )}
                  <span className="text-[10px] text-zinc-600 font-mono">
                    {relativeTime(a.created_at)}
                  </span>
                </div>
              </div>
            ))}
            <div className="pt-2 border-t border-border space-y-2">
              <p className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
                Add attachment
              </p>
              <input
                value={newAttName}
                onChange={(e) => setNewAttName(e.target.value)}
                placeholder="File name"
                data-testid="input-att-name"
                className="w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
              />
              <div className="grid grid-cols-2 gap-2">
                <input
                  value={newAttContentType}
                  onChange={(e) => setNewAttContentType(e.target.value)}
                  placeholder="content type"
                  data-testid="input-att-content-type"
                  className="rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
                />
                <input
                  value={newAttUri}
                  onChange={(e) => setNewAttUri(e.target.value)}
                  placeholder="storage URI"
                  data-testid="input-att-uri"
                  className="rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
                />
              </div>
              <button
                onClick={handleAddAttachment}
                disabled={!newAttName.trim()}
                data-testid="btn-add-attachment"
                className="text-[11px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-2.5 py-1 rounded-md transition-colors disabled:opacity-50"
              >
                Add attachment
              </button>
            </div>
          </div>
        )}

        {/* Activity tab */}
        {isEdit && activeTab === "activity" && (
          <div className="flex-1 overflow-y-auto px-5 py-4 space-y-2">
            {tabLoading && <p className="text-[12px] text-zinc-500">Loading…</p>}
            {!tabLoading && taskActivity.length === 0 && (
              <p className="text-[12px] text-zinc-500">No activity for this task yet.</p>
            )}
            {taskActivity.map((event) => (
              <div key={event.id} className="rounded-md border border-border bg-surface-2 px-3 py-2">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[12px] text-zinc-200 truncate">
                    {event.summary || humanize(event.action)}
                  </span>
                  <span className="text-[10px] text-zinc-600 font-mono shrink-0">
                    {relativeTime(event.created_at)}
                  </span>
                </div>
                <p className="text-[10px] text-zinc-500 mt-0.5">
                  {event.actor?.id ?? "system"} · {humanize(event.action)}
                </p>
              </div>
            ))}
          </div>
        )}

        {/* Footer */}
        <div className="px-5 py-3 border-t border-border flex items-center justify-between gap-2 shrink-0">
          <div>
            {mode === "edit" && onDelete && task && (
              <button
                onClick={handleDelete}
                disabled={saving}
                data-testid="btn-delete-task"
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
              data-testid="btn-cancel-task"
              className="text-[12px] text-zinc-400 hover:text-zinc-200 hover:bg-surface-3 px-3 py-1.5 rounded-md transition-colors disabled:opacity-50"
            >
              Cancel
            </button>
            <button
              onClick={handleSave}
              disabled={saving}
              data-testid="btn-save-task"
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
