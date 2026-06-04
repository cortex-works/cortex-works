import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import ProjectSelector from "../../components/work/ProjectSelector";
import TaskCard from "../../components/work/TaskCard";
import TaskDrawer from "../../components/work/TaskDrawer";
import {
  appendActivity,
  createDoc,
  createProject,
  createTask,
  deleteDoc,
  deleteProject,
  deleteTask,
  getProjectOverview,
  listProjects,
  listProjectActivity,
  listProjectDocs,
  listProjectTasks,
  moveTask,
  searchWork,
  updateDoc,
  updateProject,
  updateProjectOverview,
  updateTask,
} from "../../lib/workApi";
import {
  WORK_BOARD_COLUMNS,
  type WorkDoc,
  type WorkEvent,
  type WorkOverview,
  type WorkProject,
  type WorkSearchResult,
  type WorkTask,
  type WorkTaskStatus,
} from "../../types/work";

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

type Tab = "overview" | "board" | "docs" | "activity";

const TAB_LABELS: Record<Tab, string> = {
  overview: "Overview",
  board: "Board",
  docs: "Docs",
  activity: "Activity",
};

const COLUMN_LABELS: Record<WorkTaskStatus, string> = {
  backlog: "Backlog",
  todo: "To do",
  in_progress: "In progress",
  review: "In review",
  done: "Done",
  blocked: "Blocked",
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

// ─────────────────────────────────────────────────────────────────────────────
// New project modal (inline)
// ─────────────────────────────────────────────────────────────────────────────

interface NewProjectModalProps {
  open: boolean;
  onClose: () => void;
  onCreate: (item: Partial<WorkProject>) => Promise<void>;
}

function NewProjectModal({ open, onClose, onCreate }: NewProjectModalProps) {
  const [name, setName] = useState("");
  const [key, setKey] = useState("");
  const [description, setDescription] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (open) {
      setName("");
      setKey("");
      setDescription("");
      setError(null);
      setSaving(false);
    }
  }, [open]);

  useEffect(() => {
    if (!open) return;
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!open) return null;

  async function handleCreate() {
    if (!name.trim()) {
      setError("Project name is required.");
      return;
    }
    setSaving(true);
    setError(null);
    try {
      await onCreate({
        name: name.trim(),
        key: key.trim() || undefined,
        description: description.trim(),
      });
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setSaving(false);
    }
  }

  return (
    <div
      data-testid="new-project-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 backdrop-blur-sm p-4"
      onClick={onClose}
    >
      <div
        className="relative flex flex-col w-full max-w-md bg-surface-1 border border-border rounded-2xl shadow-card-hover overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between px-5 pt-4 pb-3 border-b border-border">
          <h2 className="text-[14px] font-semibold text-zinc-100">New project</h2>
          <button
            onClick={onClose}
            className="text-zinc-600 hover:text-zinc-200 p-1.5 rounded-lg hover:bg-surface-3 transition-colors"
            aria-label="Close"
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round">
              <path d="M18 6 6 18M6 6l12 12" />
            </svg>
          </button>
        </div>
        <div className="px-5 py-4 space-y-3">
          {error && (
            <div className="rounded-md border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-[12px] text-rose-300">
              {error}
            </div>
          )}
          <label className="block">
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Name</span>
            <input
              autoFocus
              value={name}
              onChange={(e) => setName(e.target.value)}
              data-testid="input-project-name"
              className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[13px] text-zinc-100 focus:outline-none focus:ring-1 focus:ring-accent/50"
              placeholder="e.g. Cortex Sync v2"
            />
          </label>
          <label className="block">
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">
              Key (optional)
            </span>
            <input
              value={key}
              onChange={(e) => setKey(e.target.value.toUpperCase())}
              data-testid="input-project-key"
              className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12.5px] font-mono text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
              placeholder="CS — auto-derived from name if blank"
            />
          </label>
          <label className="block">
            <span className="text-[10px] font-semibold uppercase tracking-widest text-zinc-600">Description</span>
            <textarea
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              rows={3}
              className="mt-1 w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12.5px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50 resize-y min-h-[70px]"
              placeholder="What is this project about?"
            />
          </label>
        </div>
        <div className="px-5 py-3 border-t border-border flex items-center justify-end gap-2">
          <button
            onClick={onClose}
            disabled={saving}
            className="text-[12px] text-zinc-400 hover:text-zinc-200 hover:bg-surface-3 px-3 py-1.5 rounded-md transition-colors disabled:opacity-50"
          >
            Cancel
          </button>
          <button
            onClick={handleCreate}
            disabled={saving}
            data-testid="btn-create-project"
            className="text-[12px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-3 py-1.5 rounded-md transition-colors disabled:opacity-50"
          >
            {saving ? "Creating…" : "Create project"}
          </button>
        </div>
      </div>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Quick create task form (overview tab)
// ─────────────────────────────────────────────────────────────────────────────

interface QuickCreateTaskProps {
  projectId: string;
  onCreated: () => void;
}

function QuickCreateTask({ projectId, onCreated }: QuickCreateTaskProps) {
  const [title, setTitle] = useState("");
  const [priority, setPriority] = useState<string>("medium");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!title.trim()) return;
    setSaving(true);
    setError(null);
    try {
      await createTask(projectId, { title: title.trim(), priority, status: "todo" });
      setTitle("");
      setPriority("medium");
      onCreated();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  }

  return (
    <form
      onSubmit={handleSubmit}
      data-testid="quick-create-task"
      className="rounded-xl border border-border bg-surface-2 px-4 py-3 space-y-2"
    >
      <div className="flex items-center justify-between">
        <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">Quick create</h3>
        <span className="text-[10px] text-zinc-600">⌘ Enter to add</span>
      </div>
      <div className="flex items-center gap-2">
        <input
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          placeholder="New task title…"
          data-testid="input-quick-task-title"
          className="flex-1 rounded-md border border-border bg-surface-1 px-2.5 py-1.5 text-[12.5px] text-zinc-100 focus:outline-none focus:ring-1 focus:ring-accent/50"
        />
        <select
          value={priority}
          onChange={(e) => setPriority(e.target.value)}
          className="rounded-md border border-border bg-surface-1 px-2 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
        >
          <option value="low">Low</option>
          <option value="medium">Medium</option>
          <option value="high">High</option>
          <option value="urgent">Urgent</option>
        </select>
        <button
          type="submit"
          disabled={saving || !title.trim()}
          data-testid="btn-quick-add"
          className="text-[12px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-3 py-1.5 rounded-md transition-colors disabled:opacity-50"
        >
          {saving ? "…" : "Add"}
        </button>
      </div>
      {error && <p className="text-[11px] text-rose-300">{error}</p>}
    </form>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Main Work page
// ─────────────────────────────────────────────────────────────────────────────

export default function WorkPage() {
  const [projects, setProjects] = useState<WorkProject[]>([]);
  const [projectsLoading, setProjectsLoading] = useState(true);
  const [projectsError, setProjectsError] = useState<string | null>(null);
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>("overview");
  const [projectReloadKey, setProjectReloadKey] = useState(0);
  const [dataReloadKey, setDataReloadKey] = useState(0);
  const [globalError, setGlobalError] = useState<string | null>(null);

  const [overview, setOverview] = useState<WorkOverview | null>(null);
  const [tasks, setTasks] = useState<WorkTask[]>([]);
  const [docs, setDocs] = useState<WorkDoc[]>([]);
  const [activity, setActivity] = useState<WorkEvent[]>([]);
  const [dataLoading, setDataLoading] = useState(false);

  const [taskDrawerMode, setTaskDrawerMode] = useState<"create" | "edit" | null>(null);
  const [editingTask, setEditingTask] = useState<WorkTask | null>(null);
  const [taskSaving, setTaskSaving] = useState(false);

  const [editingDoc, setEditingDoc] = useState<WorkDoc | null>(null);
  const [docTitle, setDocTitle] = useState("");
  const [docBody, setDocBody] = useState("");
  const [docSaving, setDocSaving] = useState(false);
  const [docDirty, setDocDirty] = useState(false);
  const [docError, setDocError] = useState<string | null>(null);

  const [overviewBody, setOverviewBody] = useState("");
  const [overviewSaving, setOverviewSaving] = useState(false);
  const [overviewDirty, setOverviewDirty] = useState(false);
  const [overviewError, setOverviewError] = useState<string | null>(null);

  const [searchResults, setSearchResults] = useState<WorkSearchResult[] | null>(null);
  const [searchQuery, setSearchQuery] = useState("");

  const [newProjectOpen, setNewProjectOpen] = useState(false);

  // ─── Load projects on mount + after project mutations ────────────────────
  useEffect(() => {
    let cancelled = false;
    setProjectsLoading(true);
    setProjectsError(null);
    listProjects({ limit: 100 })
      .then((res) => {
        if (cancelled) return;
        const items = (res.items ?? []) as WorkProject[];
        setProjects(items);
        if (items.length === 0) {
          setSelectedProjectId(null);
        } else if (!selectedProjectId || !items.some((p) => p.id === selectedProjectId)) {
          setSelectedProjectId(items[0].id);
        }
      })
      .catch((err) => {
        if (cancelled) return;
        setProjectsError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (!cancelled) setProjectsLoading(false);
      });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectReloadKey]);

  // ─── Load project data when project or data reload key changes ──────────
  useEffect(() => {
    if (!selectedProjectId) {
      setOverview(null);
      setTasks([]);
      setDocs([]);
      setActivity([]);
      return;
    }
    let cancelled = false;
    setDataLoading(true);
    setGlobalError(null);
    Promise.allSettled([
      getProjectOverview(selectedProjectId),
      listProjectTasks(selectedProjectId, { limit: 200 }),
      listProjectDocs(selectedProjectId, { limit: 100 }),
      listProjectActivity(selectedProjectId, 50),
    ])
      .then(([overviewRes, tasksRes, docsRes, activityRes]) => {
        if (cancelled) return;
        if (overviewRes.status === "fulfilled") {
          setOverview((overviewRes.value.item ?? null) as WorkOverview | null);
        } else {
          setOverview(null);
        }
        if (tasksRes.status === "fulfilled") {
          setTasks(((tasksRes.value.items ?? []) as WorkTask[]) ?? []);
        } else {
          setTasks([]);
        }
        if (docsRes.status === "fulfilled") {
          setDocs(((docsRes.value.items ?? []) as WorkDoc[]) ?? []);
        } else {
          setDocs([]);
        }
        if (activityRes.status === "fulfilled") {
          setActivity(((activityRes.value.items ?? []) as WorkEvent[]) ?? []);
        } else {
          setActivity([]);
        }
        const firstError = [overviewRes, tasksRes, docsRes, activityRes]
          .find((r) => r.status === "rejected") as PromiseRejectedResult | undefined;
        if (firstError) {
          setGlobalError(String(firstError.reason));
        }
      })
      .finally(() => {
        if (!cancelled) setDataLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [selectedProjectId, dataReloadKey]);

  // ─── Sync doc draft when selected doc or list changes ────────────────────
  useEffect(() => {
    if (!editingDoc) return;
    const match = docs.find((d) => d.id === editingDoc.id);
    if (match && !docDirty) {
      setEditingDoc(match);
      setDocTitle(match.title ?? "");
      setDocBody(match.body ?? "");
    }
  }, [docs, editingDoc, docDirty]);

  // ─── Sync overview body from overview doc ────────────────────────────────
  useEffect(() => {
    if (overviewDirty) return;
    if (docs.length === 0) return; // don't clear while docs are loading
    const project = projects.find((p) => p.id === selectedProjectId);
    const overviewDocId = project?.overview_doc_id;
    if (overviewDocId) {
      const overviewDoc = docs.find((d) => d.id === overviewDocId);
      setOverviewBody(overviewDoc?.body ?? "");
    } else {
      setOverviewBody("");
    }
  }, [docs, projects, selectedProjectId, overviewDirty]);

  // ─── Listen to cortex-sync SSE events for live refresh ────────────────────
  const refreshData = useCallback(() => {
    setDataReloadKey((key) => key + 1);
  }, []);

  const refreshProjects = useCallback(() => {
    setProjectReloadKey((key) => key + 1);
  }, []);

  useEffect(() => {
    function onSyncEvent(event: Event) {
      const custom = event as CustomEvent<{ type?: string; project_id?: string; id?: string }>;
      const type = custom.detail?.type;
      if (!type || !type.startsWith("work_")) return;
      const projectId = custom.detail?.project_id;

      // project-level events always refresh project list
      if (type === "work_project_updated") {
        refreshProjects();
        refreshData();
        return;
      }

      if (!projectId) {
        // no project_id → just refresh current data
        refreshData();
        return;
      }

      if (projectId === selectedProjectIdRef.current) {
        // event belongs to the currently selected project → refresh data
        refreshData();
      } else {
        // event belongs to a different project → refresh project list only
        refreshProjects();
      }
    }
    window.addEventListener("cortex-sync-event", onSyncEvent as EventListener);
    return () => window.removeEventListener("cortex-sync-event", onSyncEvent as EventListener);
  }, [refreshData, refreshProjects]);

  const selectedProjectIdRef = useRef<string | null>(null);
  useEffect(() => {
    selectedProjectIdRef.current = selectedProjectId;
  }, [selectedProjectId]);

  // ─── Derived view models ──────────────────────────────────────────────────
  const tasksByStatus = useMemo(() => {
    const groups: Record<string, WorkTask[]> = {};
    for (const col of WORK_BOARD_COLUMNS) groups[col] = [];
    for (const task of tasks) {
      const key = (task.status as string) || "backlog";
      if (!groups[key]) groups[key] = [];
      groups[key].push(task);
    }
    for (const col of WORK_BOARD_COLUMNS) {
      groups[col].sort((a, b) => {
        const ao = a.sort_order ?? 0;
        const bo = b.sort_order ?? 0;
        if (ao !== bo) return ao - bo;
        return new Date(b.updated_at).getTime() - new Date(a.updated_at).getTime();
      });
    }
    return groups;
  }, [tasks]);

  const recentTasks = useMemo(() => {
    return [...tasks]
      .sort((a, b) => new Date(b.updated_at).getTime() - new Date(a.updated_at).getTime())
      .slice(0, 6);
  }, [tasks]);

  const stats = useMemo(() => {
    return (
      overview?.stats ?? {
        total_tasks: tasks.length,
        in_progress_tasks: tasks.filter((t) => t.status === "in_progress").length,
        blocked_tasks: tasks.filter((t) => t.status === "blocked").length,
        done_tasks: tasks.filter((t) => t.status === "done").length,
      }
    );
  }, [overview, tasks]);

  const selectedProject = useMemo(
    () => projects.find((p) => p.id === selectedProjectId) ?? null,
    [projects, selectedProjectId],
  );

  // ─── Handlers ─────────────────────────────────────────────────────────────
  async function handleNewProject(item: Partial<WorkProject>) {
    const res = await createProject(item);
    const created = res.item as WorkProject | undefined;
    setNewProjectOpen(false);
    setProjectReloadKey((key) => key + 1);
    if (created?.id) {
      setSelectedProjectId(created.id);
    }
  }

  async function handleSaveTask(item: Partial<WorkTask>) {
    if (!selectedProjectId) return;
    setTaskSaving(true);
    try {
      if (taskDrawerMode === "create") {
        await createTask(selectedProjectId, item);
      } else if (editingTask) {
        await updateTask(editingTask.id, item);
      }
      setTaskDrawerMode(null);
      setEditingTask(null);
      refreshData();
    } finally {
      setTaskSaving(false);
    }
  }

  async function handleDeleteTask(task: WorkTask) {
    setTaskSaving(true);
    try {
      await deleteTask(task.id);
      setTaskDrawerMode(null);
      setEditingTask(null);
      refreshData();
    } finally {
      setTaskSaving(false);
    }
  }

  async function handleMoveTask(task: WorkTask, status: string) {
    try {
      await moveTask(task.id, status);
      refreshData();
    } catch (err) {
      setGlobalError(err instanceof Error ? err.message : String(err));
    }
  }

  function openTask(task: WorkTask) {
    setEditingTask(task);
    setTaskDrawerMode("edit");
  }

  function openNewTask() {
    if (!selectedProjectId) return;
    setEditingTask(null);
    setTaskDrawerMode("create");
  }

  async function handleSelectDoc(doc: WorkDoc) {
    setEditingDoc(doc);
    setDocTitle(doc.title ?? "");
    setDocBody(doc.body ?? "");
    setDocDirty(false);
    setDocError(null);
  }

  async function handleNewDoc() {
    if (!selectedProjectId) return;
    const res = await createDoc(selectedProjectId, {
      title: "Untitled doc",
      body: "",
      status: "draft",
    });
    const created = res.item as WorkDoc | undefined;
    refreshData();
    if (created) {
      handleSelectDoc(created);
    }
  }

  async function handleSaveDoc() {
    if (!editingDoc) return;
    if (!docTitle.trim()) {
      setDocError("Title is required.");
      return;
    }
    setDocSaving(true);
    setDocError(null);
    try {
      await updateDoc(editingDoc.id, { title: docTitle.trim(), body: docBody });
      setDocDirty(false);
      refreshData();
    } catch (err) {
      setDocError(err instanceof Error ? err.message : String(err));
    } finally {
      setDocSaving(false);
    }
  }

  async function handleDeleteDoc(doc: WorkDoc) {
    if (!window.confirm(`Delete doc "${doc.title}"?`)) return;
    try {
      await deleteDoc(doc.id);
      if (editingDoc?.id === doc.id) {
        setEditingDoc(null);
        setDocTitle("");
        setDocBody("");
        setDocDirty(false);
      }
      refreshData();
    } catch (err) {
      setGlobalError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleArchiveProject() {
    if (!selectedProject) return;
    if (!window.confirm(`Archive project "${selectedProject.name}"?`)) return;
    try {
      await deleteProject(selectedProject.id);
      setProjectReloadKey((key) => key + 1);
    } catch (err) {
      setGlobalError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleUpdateProjectMeta(patch: Partial<WorkProject>) {
    if (!selectedProject) return;
    try {
      await updateProject(selectedProject.id, patch);
      setProjectReloadKey((key) => key + 1);
    } catch (err) {
      setGlobalError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleAppendActivity(item: Partial<WorkEvent>) {
    if (!selectedProjectId) return;
    try {
      await appendActivity(selectedProjectId, item);
      refreshData();
    } catch (err) {
      setGlobalError(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleSaveOverview() {
    if (!selectedProjectId || !selectedProject) return;
    setOverviewSaving(true);
    setOverviewError(null);
    try {
      await updateProjectOverview(selectedProjectId, overviewBody);
      setOverviewDirty(false);
      refreshData();
      refreshProjects();
    } catch (err) {
      setOverviewError(err instanceof Error ? err.message : String(err));
    } finally {
      setOverviewSaving(false);
    }
  }

  async function handleSearch() {
    const q = searchQuery.trim();
    if (!q) {
      setSearchResults(null);
      return;
    }
    try {
      const res = await searchWork({
        q,
        project_id: selectedProjectId ?? undefined,
        limit: 30,
      });
      setSearchResults((res.items ?? []) as WorkSearchResult[]);
    } catch (err) {
      setGlobalError(err instanceof Error ? err.message : String(err));
    }
  }

  // ─── Render ───────────────────────────────────────────────────────────────
  return (
    <div className="h-full flex flex-col bg-surface-0 text-zinc-100">
      {/* Top bar */}
      <header className="px-6 pt-5 pb-4 border-b border-border flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <h1 className="text-lg font-semibold text-zinc-100">Work</h1>
            <span className="px-1.5 py-0.5 rounded-md bg-surface-3 text-zinc-500 text-[11px] font-mono border border-border">
              {projects.length}
            </span>
          </div>
          <p className="text-[12.5px] text-zinc-500 mt-0.5">
            Lightweight project management for Cortex Works — tasks, docs, and activity.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <ProjectSelector
            projects={projects}
            value={selectedProjectId}
            onChange={(id) => setSelectedProjectId(id)}
            disabled={projectsLoading}
          />
          <button
            onClick={() => setNewProjectOpen(true)}
            data-testid="btn-new-project"
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg border border-border text-[12px] text-zinc-300 hover:text-zinc-100 hover:bg-surface-3 transition-colors"
          >
            <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6">
              <path d="M8 3v10M3 8h10" strokeLinecap="round" />
            </svg>
            New project
          </button>
          <button
            onClick={openNewTask}
            disabled={!selectedProjectId}
            data-testid="btn-new-task"
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg border border-accent/40 bg-accent/15 text-accent hover:bg-accent/25 transition-colors text-[12px] font-medium disabled:opacity-40 disabled:cursor-not-allowed"
          >
            <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6">
              <path d="M8 3v10M3 8h10" strokeLinecap="round" />
            </svg>
            New task
          </button>
          <button
            onClick={() => {
              setProjectReloadKey((key) => key + 1);
              refreshData();
            }}
            disabled={dataLoading || projectsLoading}
            title="Refresh"
            data-testid="btn-refresh"
            className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg border border-border text-[12px] text-zinc-400 hover:text-zinc-200 hover:bg-surface-3 disabled:opacity-40 transition-colors"
          >
            <svg
              viewBox="0 0 16 16"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.5"
              className={`w-3.5 h-3.5 ${dataLoading || projectsLoading ? "animate-spin" : ""}`}
            >
              <path d="M13.5 8a5.5 5.5 0 1 1-1.1-3.3" strokeLinecap="round" />
              <path d="M13.5 3v2.5H11" strokeLinecap="round" strokeLinejoin="round" />
            </svg>
            Refresh
          </button>
        </div>
      </header>

      {/* Tabs */}
      <nav className="px-6 pt-3 flex items-center gap-1 border-b border-border">
        {(Object.keys(TAB_LABELS) as Tab[]).map((key) => (
          <button
            key={key}
            onClick={() => setTab(key)}
            data-testid={`tab-${key}`}
            className={[
              "px-3 py-1.5 text-[12.5px] font-medium transition-colors border-b-2 -mb-px",
              tab === key
                ? "text-accent border-accent"
                : "text-zinc-500 hover:text-zinc-200 border-transparent",
            ].join(" ")}
          >
            {TAB_LABELS[key]}
          </button>
        ))}
        <div className="ml-auto flex items-center gap-2 pb-1.5">
          <input
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") handleSearch();
            }}
            placeholder="Search work…"
            data-testid="search-input"
            className="w-56 rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/40"
          />
          <button
            onClick={handleSearch}
            data-testid="btn-search"
            className="text-[12px] px-2.5 py-1.5 rounded-md border border-border text-zinc-300 hover:text-zinc-100 hover:bg-surface-3 transition-colors"
          >
            Search
          </button>
        </div>
      </nav>

      {/* Body */}
      <div className="flex-1 overflow-y-auto px-6 py-5">
        {globalError && (
          <div className="mb-3 rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-[12px] text-amber-300">
            {globalError}
          </div>
        )}

        {projectsLoading && (
          <p className="text-[12.5px] text-zinc-500">Loading projects…</p>
        )}
        {projectsError && !projectsLoading && (
          <div className="rounded-md border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-[12px] text-rose-300">
            Could not load projects: {projectsError}
          </div>
        )}

        {!projectsLoading && projects.length === 0 && !projectsError && (
          <div className="rounded-xl border border-dashed border-border bg-surface-1 px-6 py-10 text-center">
            <p className="text-[14px] text-zinc-200 font-medium">No projects yet</p>
            <p className="text-[12.5px] text-zinc-500 mt-1">
              Create a project to start tracking tasks and docs.
            </p>
            <button
              onClick={() => setNewProjectOpen(true)}
              className="mt-4 text-[12.5px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-3 py-1.5 rounded-md transition-colors"
            >
              Create your first project
            </button>
          </div>
        )}

        {selectedProject && (
          <div className="mb-4 rounded-xl border border-border bg-surface-1 px-4 py-3 flex flex-wrap items-center justify-between gap-2">
            <div className="min-w-0">
              <div className="flex items-center gap-2">
                <span className="text-[10px] font-mono uppercase tracking-widest text-zinc-500">
                  {selectedProject.key}
                </span>
                <h2 className="text-[14px] font-semibold text-zinc-100 truncate">
                  {selectedProject.name}
                </h2>
              </div>
              {selectedProject.description && (
                <p className="text-[12px] text-zinc-500 mt-1 line-clamp-2">
                  {selectedProject.description}
                </p>
              )}
            </div>
            <div className="flex items-center gap-2">
              <span
                className={[
                  "text-[10px] font-semibold uppercase tracking-widest px-1.5 py-0.5 rounded-md border",
                  selectedProject.status === "archived"
                    ? "bg-rose-500/10 text-rose-300 border-rose-500/30"
                    : "bg-emerald-500/10 text-emerald-300 border-emerald-500/30",
                ].join(" ")}
              >
                {humanize(selectedProject.status)}
              </span>
              <button
                onClick={() => {
                  const next = window.prompt("Project name", selectedProject.name);
                  if (next && next.trim() && next !== selectedProject.name) {
                    handleUpdateProjectMeta({ name: next.trim() });
                  }
                }}
                className="text-[11px] text-zinc-400 hover:text-zinc-200 hover:bg-surface-3 px-2 py-1 rounded-md border border-border"
              >
                Rename
              </button>
              <button
                onClick={handleArchiveProject}
                className="text-[11px] text-rose-300 hover:text-rose-200 hover:bg-rose-500/10 px-2 py-1 rounded-md border border-rose-500/30"
              >
                Archive
              </button>
            </div>
          </div>
        )}

        {searchResults && (
          <div className="mb-4 rounded-xl border border-border bg-surface-1 px-4 py-3">
            <div className="flex items-center justify-between mb-2">
              <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">
                Search results ({searchResults.length})
              </h3>
              <button
                onClick={() => {
                  setSearchResults(null);
                  setSearchQuery("");
                }}
                className="text-[11px] text-zinc-500 hover:text-zinc-200"
              >
                Clear
              </button>
            </div>
            {searchResults.length === 0 && (
              <p className="text-[12px] text-zinc-500">No matches found.</p>
            )}
            <ul className="space-y-1.5">
              {searchResults.map((hit, idx) => (
                <li
                  key={`${hit.entity_type}-${hit.entity_id}-${idx}`}
                  className="rounded-md border border-border bg-surface-2 px-3 py-2"
                >
                  <div className="flex items-center justify-between">
                    <span className="text-[10px] font-mono uppercase tracking-widest text-zinc-500">
                      {hit.entity_type}
                    </span>
                    {(hit.score != null || hit.distance != null) && (
                      <span className="text-[10px] text-zinc-600 font-mono">
                        {hit.distance != null ? `d=${hit.distance.toFixed(3)}` : ""}
                        {hit.score != null ? ` s=${hit.score.toFixed(3)}` : ""}
                      </span>
                    )}
                  </div>
                  <p className="text-[12.5px] text-zinc-100 mt-1">{hit.title || "(untitled)"}</p>
                  {hit.snippet && (
                    <p className="text-[11.5px] text-zinc-400 mt-0.5 line-clamp-2">{hit.snippet}</p>
                  )}
                </li>
              ))}
            </ul>
          </div>
        )}

        {selectedProjectId && tab === "overview" && (
          <OverviewTab
            stats={stats}
            project={selectedProject}
            recentTasks={recentTasks}
            recentDocs={docs.slice(0, 6)}
            recentActivity={activity.slice(0, 12)}
            onOpenTask={openTask}
            onSelectDoc={handleSelectDoc}
            onCreateActivity={handleAppendActivity}
            loading={dataLoading}
            overviewBody={overviewBody}
            overviewDirty={overviewDirty}
            overviewSaving={overviewSaving}
            overviewError={overviewError}
            onOverviewBodyChange={setOverviewBody}
            onOverviewDirty={() => setOverviewDirty(true)}
            onSaveOverview={handleSaveOverview}
          />
        )}

        {selectedProjectId && tab === "board" && (
          <BoardTab
            groups={tasksByStatus}
            loading={dataLoading}
            onOpenTask={openTask}
            onMoveTask={handleMoveTask}
            onAddTask={openNewTask}
          />
        )}

        {selectedProjectId && tab === "docs" && (
          <DocsTab
            docs={docs}
            loading={dataLoading}
            selectedDoc={editingDoc}
            draftTitle={docTitle}
            draftBody={docBody}
            dirty={docDirty}
            saving={docSaving}
            error={docError}
            onSelect={handleSelectDoc}
            onNew={handleNewDoc}
            onChangeTitle={setDocTitle}
            onChangeBody={setDocBody}
            onDirty={() => setDocDirty(true)}
            onSave={handleSaveDoc}
            onDelete={handleDeleteDoc}
          />
        )}

        {selectedProjectId && tab === "activity" && (
          <ActivityTab events={activity} loading={dataLoading} />
        )}
      </div>

      <NewProjectModal
        open={newProjectOpen}
        onClose={() => setNewProjectOpen(false)}
        onCreate={handleNewProject}
      />

      <TaskDrawer
        task={editingTask}
        mode={taskDrawerMode ?? "edit"}
        open={taskDrawerMode !== null}
        saving={taskSaving}
        onClose={() => {
          setTaskDrawerMode(null);
          setEditingTask(null);
        }}
        onSave={handleSaveTask}
        onDelete={handleDeleteTask}
      />
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Overview tab
// ─────────────────────────────────────────────────────────────────────────────

interface OverviewTabProps {
  stats: { total_tasks: number; in_progress_tasks: number; blocked_tasks: number; done_tasks: number };
  project: WorkProject | null;
  recentTasks: WorkTask[];
  recentDocs: WorkDoc[];
  recentActivity: WorkEvent[];
  loading: boolean;
  overviewBody: string;
  overviewDirty: boolean;
  overviewSaving: boolean;
  overviewError: string | null;
  onOverviewBodyChange: (body: string) => void;
  onOverviewDirty: () => void;
  onSaveOverview: () => Promise<void>;
  onOpenTask: (task: WorkTask) => void;
  onSelectDoc: (doc: WorkDoc) => void;
  onCreateActivity: (item: Partial<WorkEvent>) => Promise<void>;
}

function OverviewTab({
  stats,
  project,
  recentTasks,
  recentDocs,
  recentActivity,
  loading,
  overviewBody,
  overviewDirty,
  overviewSaving,
  overviewError,
  onOverviewBodyChange,
  onOverviewDirty,
  onSaveOverview,
  onOpenTask,
  onSelectDoc,
  onCreateActivity,
}: OverviewTabProps) {
  const projectId = project?.id ?? "";
  return (
    <div className="space-y-5">
      <div className="grid grid-cols-2 md:grid-cols-4 gap-3">
        <StatCard label="Total tasks" value={stats.total_tasks} accent="zinc" />
        <StatCard label="In progress" value={stats.in_progress_tasks} accent="amber" />
        <StatCard label="Blocked" value={stats.blocked_tasks} accent="rose" />
        <StatCard label="Done" value={stats.done_tasks} accent="emerald" />
      </div>

      <div className="grid grid-cols-1 lg:grid-cols-3 gap-4">
        <div className="lg:col-span-2 space-y-4">
          {project && (
            <div className="rounded-xl border border-border bg-surface-1 px-4 py-3">
              <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500 mb-2">
                About this project
              </h3>
              <p className="text-[12.5px] text-zinc-300 leading-relaxed">
                {project.description?.trim() ||
                  "No description yet. Add one to give your team context for this project."}
              </p>
            </div>
          )}

          {/* Overview doc editor */}
          {projectId && (
            <div className="rounded-xl border border-border bg-surface-1 flex flex-col">
              <div className="px-4 py-3 border-b border-border flex items-center justify-between gap-2">
                <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">
                  Project overview
                </h3>
                <div className="flex items-center gap-2">
                  <span className="text-[10.5px] text-zinc-500">
                    {overviewDirty ? "Unsaved changes" : "Saved"}
                  </span>
                  <button
                    onClick={onSaveOverview}
                    disabled={overviewSaving || !overviewDirty}
                    data-testid="btn-save-overview"
                    className="text-[11px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-2 py-0.5 rounded-md transition-colors disabled:opacity-50"
                  >
                    {overviewSaving ? "Saving…" : "Save"}
                  </button>
                </div>
              </div>
              {overviewError && (
                <div className="mx-4 mt-3 rounded-md border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-[12px] text-rose-300">
                  {overviewError}
                </div>
              )}
              <textarea
                value={overviewBody}
                onChange={(e) => {
                  onOverviewBodyChange(e.target.value);
                  onOverviewDirty();
                }}
                data-testid="overview-textarea"
                className="flex-1 min-h-[200px] bg-transparent px-4 py-3 text-[13px] text-zinc-200 leading-relaxed font-mono focus:outline-none resize-y"
                placeholder="Write a project overview in markdown…"
              />
            </div>
          )}

          {projectId && <QuickCreateTask projectId={projectId} onCreated={() => window.location.reload()} />}

          <div className="rounded-xl border border-border bg-surface-1">
            <div className="px-4 py-3 border-b border-border flex items-center justify-between">
              <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">
                Recent tasks
              </h3>
              <span className="text-[10px] text-zinc-600">{recentTasks.length}</span>
            </div>
            <ul className="divide-y divide-border">
              {loading && (
                <li className="px-4 py-3 text-[12px] text-zinc-500">Loading…</li>
              )}
              {!loading && recentTasks.length === 0 && (
                <li className="px-4 py-3 text-[12px] text-zinc-500">No tasks yet.</li>
              )}
              {recentTasks.map((task) => (
                <li key={task.id}>
                  <button
                    onClick={() => onOpenTask(task)}
                    className="w-full text-left px-4 py-2.5 hover:bg-surface-2 transition-colors"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[12.5px] text-zinc-100 truncate">
                        <span className="font-mono text-[10px] text-zinc-500 mr-2">
                          {task.task_key || task.id.slice(0, 8)}
                        </span>
                        {task.title}
                      </span>
                      <span className="text-[10.5px] text-zinc-500 font-mono">
                        {relativeTime(task.updated_at)}
                      </span>
                    </div>
                  </button>
                </li>
              ))}
            </ul>
          </div>

          <div className="rounded-xl border border-border bg-surface-1">
            <div className="px-4 py-3 border-b border-border flex items-center justify-between">
              <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">
                Recent docs
              </h3>
              <span className="text-[10px] text-zinc-600">{recentDocs.length}</span>
            </div>
            <ul className="divide-y divide-border">
              {recentDocs.length === 0 && (
                <li className="px-4 py-3 text-[12px] text-zinc-500">No docs yet.</li>
              )}
              {recentDocs.map((doc) => (
                <li key={doc.id}>
                  <button
                    onClick={() => onSelectDoc(doc)}
                    className="w-full text-left px-4 py-2.5 hover:bg-surface-2 transition-colors"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[12.5px] text-zinc-100 truncate">{doc.title}</span>
                      <span className="text-[10.5px] text-zinc-500 font-mono">
                        v{doc.version} · {relativeTime(doc.updated_at)}
                      </span>
                    </div>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        </div>

        <div className="space-y-4">
          <div className="rounded-xl border border-border bg-surface-1">
            <div className="px-4 py-3 border-b border-border">
              <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">
                Recent activity
              </h3>
            </div>
            <ul className="px-4 py-3 space-y-2">
              {recentActivity.length === 0 && (
                <li className="text-[12px] text-zinc-500">No activity yet.</li>
              )}
              {recentActivity.map((event) => (
                <li key={event.id} className="text-[12px] text-zinc-300">
                  <div className="flex items-center justify-between gap-2">
                    <span className="truncate">
                      <span className="text-zinc-500 mr-1.5">
                        {event.actor?.id ?? "system"}:
                      </span>
                      {event.summary || humanize(event.action)}
                    </span>
                    <span className="text-[10.5px] text-zinc-500 font-mono shrink-0">
                      {relativeTime(event.created_at)}
                    </span>
                  </div>
                </li>
              ))}
            </ul>
          </div>

          <div className="rounded-xl border border-border bg-surface-1 px-4 py-3 space-y-2">
            <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">
              Log activity
            </h3>
            <ActivityQuickForm onCreate={onCreateActivity} />
          </div>
        </div>
      </div>
    </div>
  );
}

interface StatCardProps {
  label: string;
  value: number;
  accent: "zinc" | "amber" | "rose" | "emerald";
}

function StatCard({ label, value, accent }: StatCardProps) {
  const accentClass =
    accent === "amber"
      ? "text-amber-300"
      : accent === "rose"
        ? "text-rose-300"
        : accent === "emerald"
          ? "text-emerald-300"
          : "text-zinc-100";
  return (
    <div className="rounded-xl border border-border bg-surface-1 px-4 py-3">
      <p className="text-[10.5px] font-semibold uppercase tracking-widest text-zinc-500">
        {label}
      </p>
      <p className={`mt-1 text-2xl font-semibold tabular-nums ${accentClass}`}>{value}</p>
    </div>
  );
}

interface ActivityQuickFormProps {
  onCreate: (item: Partial<WorkEvent>) => Promise<void>;
}

function ActivityQuickForm({ onCreate }: ActivityQuickFormProps) {
  const [action, setAction] = useState("");
  const [summary, setSummary] = useState("");
  const [saving, setSaving] = useState(false);
  return (
    <form
      onSubmit={async (e) => {
        e.preventDefault();
        if (!action.trim()) return;
        setSaving(true);
        try {
          await onCreate({ action: action.trim(), summary: summary.trim() });
          setAction("");
          setSummary("");
        } finally {
          setSaving(false);
        }
      }}
      className="space-y-2"
    >
      <input
        value={action}
        onChange={(e) => setAction(e.target.value)}
        placeholder="Action (e.g. standup, retro)"
        className="w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50"
      />
      <textarea
        value={summary}
        onChange={(e) => setSummary(e.target.value)}
        rows={2}
        placeholder="Notes…"
        className="w-full rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-[12px] text-zinc-200 focus:outline-none focus:ring-1 focus:ring-accent/50 resize-y min-h-[60px]"
      />
      <button
        type="submit"
        disabled={saving || !action.trim()}
        className="text-[12px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-3 py-1.5 rounded-md transition-colors disabled:opacity-50"
      >
        {saving ? "Logging…" : "Log activity"}
      </button>
    </form>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Board tab
// ─────────────────────────────────────────────────────────────────────────────

interface BoardTabProps {
  groups: Record<string, WorkTask[]>;
  loading: boolean;
  onOpenTask: (task: WorkTask) => void;
  onMoveTask: (task: WorkTask, status: string) => void;
  onAddTask: () => void;
}

function BoardTab({ groups, loading, onOpenTask, onMoveTask, onAddTask }: BoardTabProps) {
  return (
    <div data-testid="board-tab" className="flex gap-3 overflow-x-auto pb-2">
      {WORK_BOARD_COLUMNS.map((column) => {
        const tasks = groups[column] ?? [];
        return (
          <div
            key={column}
            data-testid={`board-column-${column}`}
            className="flex-1 min-w-[260px] max-w-[320px] flex flex-col rounded-xl border border-border bg-surface-1"
          >
            <div className="px-3 py-2 border-b border-border flex items-center justify-between">
              <div className="flex items-center gap-1.5">
                <span className="w-1.5 h-1.5 rounded-full bg-zinc-500" />
                <h3 className="text-[11.5px] font-semibold uppercase tracking-widest text-zinc-300">
                  {COLUMN_LABELS[column]}
                </h3>
              </div>
              <span className="text-[10px] font-mono text-zinc-500">{tasks.length}</span>
            </div>
            <div className="flex-1 overflow-y-auto px-2 py-2 space-y-2 min-h-[120px]">
              {loading && (
                <p className="text-[11.5px] text-zinc-500 px-1.5">Loading…</p>
              )}
              {!loading && tasks.length === 0 && (
                <p className="text-[11.5px] text-zinc-600 px-1.5 italic">No tasks</p>
              )}
              {tasks.map((task) => (
                <div key={task.id} className="space-y-1">
                  <TaskCard task={task} onOpen={onOpenTask} />
                  <div className="flex items-center gap-1 px-1.5 flex-wrap">
                    {WORK_BOARD_COLUMNS.filter((c) => c !== column).map((other) => (
                      <button
                        key={other}
                        onClick={() => onMoveTask(task, other)}
                        className="text-[9.5px] text-zinc-500 hover:text-accent px-1.5 py-0.5 rounded border border-border hover:border-accent/40 transition-colors"
                      >
                        → {COLUMN_LABELS[other]}
                      </button>
                    ))}
                  </div>
                </div>
              ))}
            </div>
            <div className="px-2 py-2 border-t border-border">
              <button
                onClick={onAddTask}
                className="w-full text-[11.5px] text-zinc-500 hover:text-accent hover:bg-surface-2 py-1.5 rounded-md border border-dashed border-border transition-colors"
              >
                + Add task
              </button>
            </div>
          </div>
        );
      })}
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Docs tab
// ─────────────────────────────────────────────────────────────────────────────

interface DocsTabProps {
  docs: WorkDoc[];
  loading: boolean;
  selectedDoc: WorkDoc | null;
  draftTitle: string;
  draftBody: string;
  dirty: boolean;
  saving: boolean;
  error: string | null;
  onSelect: (doc: WorkDoc) => Promise<void>;
  onNew: () => void;
  onChangeTitle: (value: string) => void;
  onChangeBody: (value: string) => void;
  onDirty: () => void;
  onSave: () => Promise<void>;
  onDelete: (doc: WorkDoc) => Promise<void>;
}

function DocsTab({
  docs,
  loading,
  selectedDoc,
  draftTitle,
  draftBody,
  dirty,
  saving,
  error,
  onSelect,
  onNew,
  onChangeTitle,
  onChangeBody,
  onDirty,
  onSave,
  onDelete,
}: DocsTabProps) {
  return (
    <div data-testid="docs-tab" className="grid grid-cols-1 lg:grid-cols-[280px_1fr] gap-4 h-full min-h-[500px]">
      <div className="rounded-xl border border-border bg-surface-1 flex flex-col">
        <div className="px-3 py-2 border-b border-border flex items-center justify-between">
          <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">
            Docs
          </h3>
          <button
            onClick={onNew}
            data-testid="btn-new-doc"
            className="text-[11px] text-accent hover:text-accent/80 px-1.5 py-0.5 rounded border border-accent/30 hover:bg-accent/10"
          >
            + New
          </button>
        </div>
        <ul className="flex-1 overflow-y-auto divide-y divide-border">
          {loading && (
            <li className="px-3 py-2 text-[12px] text-zinc-500">Loading…</li>
          )}
          {!loading && docs.length === 0 && (
            <li className="px-3 py-3 text-[12px] text-zinc-500">
              No docs yet. Create one to capture decisions, specs, or notes.
            </li>
          )}
          {docs.map((doc) => {
            const isActive = selectedDoc?.id === doc.id;
            return (
              <li key={doc.id}>
                <button
                  onClick={() => onSelect(doc)}
                  className={[
                    "w-full text-left px-3 py-2 transition-colors",
                    isActive ? "bg-surface-3" : "hover:bg-surface-2",
                  ].join(" ")}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[12.5px] text-zinc-100 truncate">{doc.title}</span>
                    <span className="text-[10px] font-mono text-zinc-500 shrink-0">
                      v{doc.version}
                    </span>
                  </div>
                  <p className="text-[10.5px] text-zinc-500 mt-0.5">
                    {relativeTime(doc.updated_at)} · {humanize(doc.status)}
                  </p>
                </button>
              </li>
            );
          })}
        </ul>
      </div>

      <div className="rounded-xl border border-border bg-surface-1 flex flex-col">
        {selectedDoc ? (
          <>
            <div className="px-4 py-3 border-b border-border flex items-center justify-between gap-2">
              <input
                value={draftTitle}
                onChange={(e) => {
                  onChangeTitle(e.target.value);
                  onDirty();
                }}
                data-testid="input-doc-title"
                className="flex-1 bg-transparent text-[15px] font-semibold text-zinc-100 focus:outline-none"
                placeholder="Untitled doc"
              />
              <span className="text-[10.5px] font-mono text-zinc-500">
                v{selectedDoc.version}
              </span>
              <span className="text-[10.5px] text-zinc-500">
                {dirty ? "Unsaved changes" : "Saved"}
              </span>
              <button
                onClick={onSave}
                disabled={saving || !dirty}
                data-testid="btn-save-doc"
                className="text-[12px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-2.5 py-1 rounded-md transition-colors disabled:opacity-50"
              >
                {saving ? "Saving…" : "Save"}
              </button>
              <button
                onClick={() => onDelete(selectedDoc)}
                data-testid="btn-delete-doc"
                className="text-[11.5px] text-rose-400 hover:text-rose-300 hover:bg-rose-500/10 px-2 py-1 rounded-md border border-rose-500/30"
              >
                Delete
              </button>
            </div>
            {error && (
              <div className="mx-4 mt-3 rounded-md border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-[12px] text-rose-300">
                {error}
              </div>
            )}
            <textarea
              value={draftBody}
              onChange={(e) => {
                onChangeBody(e.target.value);
                onDirty();
              }}
              data-testid="input-doc-body"
              className="flex-1 min-h-[400px] bg-transparent px-4 py-3 text-[13px] text-zinc-200 leading-relaxed font-mono focus:outline-none resize-none"
              placeholder="Write markdown…"
            />
          </>
        ) : (
          <div className="flex-1 flex items-center justify-center text-center px-6 py-10">
            <div>
              <p className="text-[13px] text-zinc-300 font-medium">No doc selected</p>
              <p className="text-[12px] text-zinc-500 mt-1">
                Pick a doc from the list or create a new one to start writing.
              </p>
              <button
                onClick={onNew}
                className="mt-3 text-[12px] font-medium bg-accent/20 text-accent hover:bg-accent/30 border border-accent/30 px-3 py-1.5 rounded-md transition-colors"
              >
                + New doc
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Activity tab
// ─────────────────────────────────────────────────────────────────────────────

interface ActivityTabProps {
  events: WorkEvent[];
  loading: boolean;
}

function ActivityTab({ events, loading }: ActivityTabProps) {
  return (
    <div data-testid="activity-tab" className="rounded-xl border border-border bg-surface-1">
      <div className="px-4 py-3 border-b border-border">
        <h3 className="text-[12px] font-semibold uppercase tracking-widest text-zinc-500">
          Project activity
        </h3>
      </div>
      <ul className="divide-y divide-border">
        {loading && (
          <li className="px-4 py-3 text-[12px] text-zinc-500">Loading…</li>
        )}
        {!loading && events.length === 0 && (
          <li className="px-4 py-3 text-[12px] text-zinc-500">No activity yet.</li>
        )}
        {events.map((event) => (
          <li key={event.id} className="px-4 py-3">
            <div className="flex items-center justify-between gap-2">
              <div className="min-w-0">
                <div className="flex items-center gap-2 text-[12.5px] text-zinc-200">
                  <span className="text-[10px] font-mono uppercase tracking-widest text-zinc-500">
                    {event.entity_type}
                  </span>
                  <span className="truncate">{event.summary || humanize(event.action)}</span>
                </div>
                <p className="text-[10.5px] text-zinc-500 mt-0.5">
                  <span>{event.actor?.id ?? "system"}</span>
                  <span className="mx-1.5">·</span>
                  <span>{humanize(event.action)}</span>
                </p>
              </div>
              <span className="text-[10.5px] text-zinc-500 font-mono shrink-0">
                {relativeTime(event.created_at)}
              </span>
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}
