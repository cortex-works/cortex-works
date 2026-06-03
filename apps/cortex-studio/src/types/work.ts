// ─────────────────────────────────────────────────────────────────────────────
// Domain types for the Work module (project management layer of Cortex Works).
// These mirror the Work entities exposed by the cortex-db store and the
// `/api/work/*` REST surface in cortex-sync.
// ─────────────────────────────────────────────────────────────────────────────

export const WORK_BOARD_COLUMNS = [
  "backlog",
  "todo",
  "in_progress",
  "review",
  "done",
  "blocked",
] as const;

export type WorkTaskStatus = (typeof WORK_BOARD_COLUMNS)[number];

export const WORK_TASK_STATUSES: readonly WorkTaskStatus[] = WORK_BOARD_COLUMNS;

export const WORK_TASK_PRIORITIES = ["low", "medium", "high", "urgent"] as const;
export type WorkTaskPriority = (typeof WORK_TASK_PRIORITIES)[number];

export const WORK_PROJECT_STATUSES = ["active", "archived"] as const;
export type WorkProjectStatus = (typeof WORK_PROJECT_STATUSES)[number];

export const WORK_DOC_STATUSES = ["draft", "published", "archived"] as const;
export type WorkDocStatus = (typeof WORK_DOC_STATUSES)[number];

export type WorkEntityType =
  | "project"
  | "task"
  | "doc"
  | "comment"
  | "link"
  | "attachment"
  | "event";

export interface WorkActor {
  kind: string;
  id: string;
  source_surface: string;
  display_name?: string;
  source_ide?: string;
  machine_name?: string;
  os_user?: string;
}

export const DEFAULT_WORK_ACTOR: WorkActor = {
  kind: "studio_user",
  id: "local",
  source_surface: "studio",
};

export interface WorkProject {
  id: string;
  name: string;
  key: string;
  description: string;
  status: WorkProjectStatus | string;
  codebase_path?: string;
  overview_doc_id?: string;
  source?: string;
  last_activity_at?: string;
  settings?: Record<string, unknown>;
  created_at: string;
  updated_at: string;
  archived_at?: string | null;
  deleted_at?: string | null;
  data?: Record<string, unknown>;
}

export interface WorkTask {
  id: string;
  project_id: string;
  task_key: string;
  title: string;
  description: string;
  status: WorkTaskStatus | string;
  priority: WorkTaskPriority | string;
  labels: string[];
  assignee_agent_id: string;
  acceptance_criteria: string[];
  sort_order?: number | null;
  parent_id?: string;
  sprint_id?: string;
  task_type?: string;
  source_surface?: string;
  codebase_path?: string;
  estimate_points?: number;
  progress?: number;
  due_at?: string;
  closed_at?: string;
  refs?: string[];
  reporter_agent_id?: string;
  created_at: string;
  updated_at: string;
  archived_at?: string | null;
  deleted_at?: string | null;
  data?: Record<string, unknown>;
}

export interface WorkDoc {
  id: string;
  project_id: string;
  title: string;
  slug: string;
  body: string;
  version: number;
  status: WorkDocStatus | string;
  labels: string[];
  parent_id?: string;
  doc_type?: string;
  path?: string;
  created_by?: string;
  updated_by?: string;
  created_at: string;
  updated_at: string;
  archived_at?: string | null;
  deleted_at?: string | null;
  data?: Record<string, unknown>;
}

export interface WorkComment {
  id: string;
  project_id: string;
  entity_type: WorkEntityType | string;
  entity_id: string;
  body: string;
  actor?: WorkActor | null;
  created_at: string;
  updated_at: string;
  data?: Record<string, unknown>;
}

export interface WorkLink {
  id: string;
  project_id: string;
  source_type: WorkEntityType | string;
  source_id: string;
  target_type: WorkEntityType | string;
  target_id: string;
  target_uri?: string;
  relation: string;
  confidence?: number;
  created_by?: string;
  created_at: string;
  updated_at: string;
  deleted_at?: string | null;
  data?: Record<string, unknown>;
}

export interface WorkAttachment {
  id: string;
  project_id: string;
  entity_type: WorkEntityType | string;
  entity_id: string;
  name: string;
  content_type: string;
  storage_uri: string;
  size_bytes?: number | null;
  content_hash?: string;
  summary?: string;
  created_by?: string;
  created_at: string;
  updated_at: string;
  deleted_at?: string | null;
  data?: Record<string, unknown>;
}

export interface WorkEvent {
  id: string;
  project_id: string;
  entity_type: WorkEntityType | string;
  entity_id: string;
  action: string;
  actor?: WorkActor | null;
  summary: string;
  source_surface?: string;
  before_json?: string;
  after_json?: string;
  memory_entry_id?: string;
  created_at: string;
  data?: Record<string, unknown>;
}

export interface WorkSearchResult {
  entity_type: WorkEntityType | string;
  entity_id: string;
  title: string;
  snippet: string;
  project_id: string;
  score?: number | null;
  distance?: number | null;
}

export interface WorkOverviewStats {
  total_tasks: number;
  in_progress_tasks: number;
  blocked_tasks: number;
  done_tasks: number;
}

export interface WorkOverview {
  project: WorkProject;
  stats: WorkOverviewStats;
  recent_tasks: WorkTask[];
  recent_docs: WorkDoc[];
  recent_activity: WorkEvent[];
}

export interface WorkListQuery {
  status?: string;
  priority?: string;
  q?: string;
  limit?: number;
  offset?: number;
}

export interface WorkRelationQuery {
  entity_type?: string;
  entity_id?: string;
  limit?: number;
  offset?: number;
}

export interface WorkSearchQuery {
  project_id?: string;
  q: string;
  limit?: number;
  offset?: number;
}

export interface WorkEnvelope<T> {
  ok: boolean;
  item?: T;
  items?: T;
  total?: number;
  deleted?: boolean;
  message?: string;
  error?: string;
}
