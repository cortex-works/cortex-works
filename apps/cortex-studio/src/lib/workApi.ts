import type {
  WorkActor,
  WorkAttachment,
  WorkComment,
  WorkDoc,
  WorkEnvelope,
  WorkEvent,
  WorkLink,
  WorkListQuery,
  WorkOverview,
  WorkProject,
  WorkRelationQuery,
  WorkSearchQuery,
  WorkSearchResult,
  WorkTask,
} from "../types/work";

// ─────────────────────────────────────────────────────────────────────────────
// Work API client — uses cortex-sync's REST surface under `/api/work`.
// Avoids Tauri invoke so the page works in plain Vite dev too.
// ─────────────────────────────────────────────────────────────────────────────

export const API_BASE = "http://127.0.0.1:47474";

const WORK_BASE = `${API_BASE}/api/work`;

const DEFAULT_ACTOR: WorkActor = {
  kind: "studio_user",
  id: "local",
  source_surface: "studio",
};

const DEFAULT_LIMIT = 50;
const MAX_LIMIT = 200;

function clampLimit(value?: number): number {
  if (!Number.isFinite(value)) return DEFAULT_LIMIT;
  const n = Math.max(1, Math.floor(value as number));
  return Math.min(MAX_LIMIT, n);
}

function clampOffset(value?: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.max(0, Math.floor(value as number));
}

function buildQuery(params: Record<string, string | number | undefined | null>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === null) continue;
    const str = String(value).trim();
    if (str === "") continue;
    search.set(key, str);
  }
  const s = search.toString();
  return s.length === 0 ? "" : `?${s}`;
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${WORK_BASE}${path}`, {
    headers: { "Content-Type": "application/json" },
    ...init,
  });
  let body: WorkEnvelope<unknown> | null = null;
  try {
    body = (await res.json()) as WorkEnvelope<unknown>;
  } catch {
    body = null;
  }
  if (!res.ok || !body || body.ok === false) {
    const message = body?.error || `${res.status} ${res.statusText}`;
    throw new Error(message);
  }
  return (body as unknown) as T;
}

function withList(query?: WorkListQuery): string {
  return buildQuery({
    status: query?.status,
    priority: query?.priority,
    q: query?.q,
    limit: clampLimit(query?.limit ?? DEFAULT_LIMIT),
    offset: clampOffset(query?.offset),
  });
}

function withRelation(query?: WorkRelationQuery): string {
  return buildQuery({
    entity_type: query?.entity_type,
    entity_id: query?.entity_id,
    limit: clampLimit(query?.limit ?? DEFAULT_LIMIT),
    offset: clampOffset(query?.offset),
  });
}

function withSearch(query: WorkSearchQuery): string {
  return buildQuery({
    project_id: query.project_id,
    q: query.q,
    limit: clampLimit(query.limit ?? DEFAULT_LIMIT),
    offset: clampOffset(query.offset),
  });
}

function withSimpleList(limit?: number, offset?: number): string {
  return buildQuery({
    limit: clampLimit(limit ?? DEFAULT_LIMIT),
    offset: clampOffset(offset),
  });
}

function bodyFor<T>(item: T, actor?: WorkActor): string {
  return JSON.stringify({ item, actor: actor ?? DEFAULT_ACTOR });
}

function bodyWithActor(actor?: WorkActor): string {
  return JSON.stringify({ actor: actor ?? DEFAULT_ACTOR });
}

// ─── Projects ────────────────────────────────────────────────────────────────

export function listProjects(query?: WorkListQuery): Promise<WorkEnvelope<WorkProject[]>> {
  return request(`/projects${withList(query)}`);
}

export function getProject(id: string): Promise<WorkEnvelope<WorkProject>> {
  return request(`/projects/${encodeURIComponent(id)}`);
}

export function getProjectOverview(id: string): Promise<WorkEnvelope<WorkOverview>> {
  return request(`/projects/${encodeURIComponent(id)}/overview`);
}

export function createProject(
  item: Partial<WorkProject>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkProject>> {
  return request(`/projects`, { method: "POST", body: bodyFor(item, actor) });
}

export function updateProject(
  id: string,
  item: Partial<WorkProject>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkProject>> {
  return request(`/projects/${encodeURIComponent(id)}`, {
    method: "PATCH",
    body: bodyFor(item, actor),
  });
}

export function deleteProject(
  id: string,
  actor?: WorkActor,
): Promise<WorkEnvelope<null>> {
  return request(`/projects/${encodeURIComponent(id)}`, {
    method: "DELETE",
    body: bodyWithActor(actor),
  });
}

// ─── Tasks ───────────────────────────────────────────────────────────────────

export function listProjectTasks(
  projectId: string,
  query?: WorkListQuery,
): Promise<WorkEnvelope<WorkTask[]>> {
  return request(`/projects/${encodeURIComponent(projectId)}/tasks${withList(query)}`);
}

export function getTask(id: string): Promise<WorkEnvelope<WorkTask>> {
  return request(`/tasks/${encodeURIComponent(id)}`);
}

export function createTask(
  projectId: string,
  item: Partial<WorkTask>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkTask>> {
  return request(`/projects/${encodeURIComponent(projectId)}/tasks`, {
    method: "POST",
    body: bodyFor(item, actor),
  });
}

export function updateTask(
  id: string,
  item: Partial<WorkTask>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkTask>> {
  return request(`/tasks/${encodeURIComponent(id)}`, {
    method: "PATCH",
    body: bodyFor(item, actor),
  });
}

export function moveTask(
  id: string,
  status: string,
  sortOrder?: number,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkTask>> {
  return request(`/tasks/${encodeURIComponent(id)}/move`, {
    method: "POST",
    body: bodyFor({ status, sort_order: sortOrder }, actor),
  });
}

export function deleteTask(id: string, actor?: WorkActor): Promise<WorkEnvelope<null>> {
  return request(`/tasks/${encodeURIComponent(id)}`, {
    method: "DELETE",
    body: bodyWithActor(actor),
  });
}

// ─── Docs ────────────────────────────────────────────────────────────────────

export function listProjectDocs(
  projectId: string,
  query?: WorkListQuery,
): Promise<WorkEnvelope<WorkDoc[]>> {
  return request(`/projects/${encodeURIComponent(projectId)}/docs${withList(query)}`);
}

export function getDoc(id: string): Promise<WorkEnvelope<WorkDoc>> {
  return request(`/docs/${encodeURIComponent(id)}`);
}

export function createDoc(
  projectId: string,
  item: Partial<WorkDoc>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkDoc>> {
  return request(`/projects/${encodeURIComponent(projectId)}/docs`, {
    method: "POST",
    body: bodyFor(item, actor),
  });
}

export function updateDoc(
  id: string,
  item: Partial<WorkDoc>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkDoc>> {
  return request(`/docs/${encodeURIComponent(id)}`, {
    method: "PATCH",
    body: bodyFor(item, actor),
  });
}

export function deleteDoc(id: string, actor?: WorkActor): Promise<WorkEnvelope<null>> {
  return request(`/docs/${encodeURIComponent(id)}`, {
    method: "DELETE",
    body: bodyWithActor(actor),
  });
}

// ─── Comments ────────────────────────────────────────────────────────────────

export function listProjectComments(
  projectId: string,
  query?: WorkRelationQuery,
): Promise<WorkEnvelope<WorkComment[]>> {
  return request(`/projects/${encodeURIComponent(projectId)}/comments${withRelation(query)}`);
}

export function createComment(
  projectId: string,
  item: Partial<WorkComment>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkComment>> {
  return request(`/projects/${encodeURIComponent(projectId)}/comments`, {
    method: "POST",
    body: bodyFor(item, actor),
  });
}

export function listTaskComments(
  taskId: string,
  query?: WorkRelationQuery,
): Promise<WorkEnvelope<WorkComment[]>> {
  return request(`/tasks/${encodeURIComponent(taskId)}/comments${withRelation(query)}`);
}

export function createTaskComment(
  taskId: string,
  item: Partial<WorkComment>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkComment>> {
  return request(`/tasks/${encodeURIComponent(taskId)}/comments`, {
    method: "POST",
    body: bodyFor(item, actor),
  });
}

export function listDocComments(
  docId: string,
  query?: WorkRelationQuery,
): Promise<WorkEnvelope<WorkComment[]>> {
  return request(`/docs/${encodeURIComponent(docId)}/comments${withRelation(query)}`);
}

export function createDocComment(
  docId: string,
  item: Partial<WorkComment>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkComment>> {
  return request(`/docs/${encodeURIComponent(docId)}/comments`, {
    method: "POST",
    body: bodyFor(item, actor),
  });
}

// ─── Links ───────────────────────────────────────────────────────────────────

export function listProjectLinks(
  projectId: string,
  query?: WorkRelationQuery,
): Promise<WorkEnvelope<WorkLink[]>> {
  return request(`/projects/${encodeURIComponent(projectId)}/links${withRelation(query)}`);
}

export function createLink(
  projectId: string,
  item: Partial<WorkLink>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkLink>> {
  return request(`/projects/${encodeURIComponent(projectId)}/links`, {
    method: "POST",
    body: bodyFor(item, actor),
  });
}

export function listTaskLinks(
  taskId: string,
  query?: WorkRelationQuery,
): Promise<WorkEnvelope<WorkLink[]>> {
  return request(`/tasks/${encodeURIComponent(taskId)}/links${withRelation(query)}`);
}

export function createTaskLink(
  taskId: string,
  item: Partial<WorkLink>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkLink>> {
  return request(`/tasks/${encodeURIComponent(taskId)}/links`, {
    method: "POST",
    body: bodyFor(item, actor),
  });
}

export function deleteLink(id: string, actor?: WorkActor): Promise<WorkEnvelope<null>> {
  return request(`/links/${encodeURIComponent(id)}`, {
    method: "DELETE",
    body: bodyWithActor(actor),
  });
}

// ─── Attachments ─────────────────────────────────────────────────────────────

export function listProjectAttachments(
  projectId: string,
  query?: WorkRelationQuery,
): Promise<WorkEnvelope<WorkAttachment[]>> {
  return request(`/projects/${encodeURIComponent(projectId)}/attachments${withRelation(query)}`);
}

export function createAttachment(
  projectId: string,
  item: Partial<WorkAttachment>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkAttachment>> {
  return request(`/projects/${encodeURIComponent(projectId)}/attachments`, {
    method: "POST",
    body: bodyFor(item, actor),
  });
}

export function listTaskAttachments(
  taskId: string,
  query?: WorkRelationQuery,
): Promise<WorkEnvelope<WorkAttachment[]>> {
  return request(`/tasks/${encodeURIComponent(taskId)}/attachments${withRelation(query)}`);
}

export function createTaskAttachment(
  taskId: string,
  item: Partial<WorkAttachment>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkAttachment>> {
  return request(`/tasks/${encodeURIComponent(taskId)}/attachments`, {
    method: "POST",
    body: bodyFor(item, actor),
  });
}

export function deleteAttachment(
  id: string,
  actor?: WorkActor,
): Promise<WorkEnvelope<null>> {
  return request(`/attachments/${encodeURIComponent(id)}`, {
    method: "DELETE",
    body: bodyWithActor(actor),
  });
}

// ─── Activity / Events ──────────────────────────────────────────────────────

export function listProjectActivity(
  projectId: string,
  limit = 50,
  offset = 0,
): Promise<WorkEnvelope<WorkEvent[]>> {
  return request(`/projects/${encodeURIComponent(projectId)}/activity${withSimpleList(limit, offset)}`);
}

export function appendActivity(
  projectId: string,
  item: Partial<WorkEvent>,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkEvent>> {
  return request(`/projects/${encodeURIComponent(projectId)}/activity`, {
    method: "POST",
    body: bodyFor(item, actor),
  });
}

// ─── Overview ────────────────────────────────────────────────────────────────

export function updateProjectOverview(
  projectId: string,
  body: string,
  title?: string,
  path?: string,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkProject>> {
  return request(`/projects/${encodeURIComponent(projectId)}/overview`, {
    method: "PUT",
    body: bodyFor({ body, title, path }, actor),
  });
}

// ─── Memory Link ─────────────────────────────────────────────────────────────

export function linkRecentMemory(
  taskId: string,
  limit = 5,
  actor?: WorkActor,
): Promise<WorkEnvelope<WorkLink[]>> {
  return request(`/tasks/${encodeURIComponent(taskId)}/link-recent-memory`, {
    method: "POST",
    body: bodyFor({ limit }, actor),
  });
}

// ─── Search ──────────────────────────────────────────────────────────────────

export function searchWork(
  query: WorkSearchQuery,
): Promise<WorkEnvelope<WorkSearchResult[]>> {
  if (!query.q || query.q.trim() === "") {
    return Promise.resolve({ ok: true, items: [] } as WorkEnvelope<WorkSearchResult[]>);
  }
  return request(`/search`, {
    method: "POST",
    body: JSON.stringify({
      q: query.q,
      project_id: query.project_id,
      limit: clampLimit(query.limit ?? DEFAULT_LIMIT),
      offset: clampOffset(query.offset),
    }),
  });
}
