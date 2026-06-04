// ─────────────────────────────────────────────────────────────────────────────
// Domain types for cortex-studio memory entries
// ─────────────────────────────────────────────────────────────────────────────

/** Normalised IDE / agent identifier. */
export type IdeKey =
  | "vscode"
  | "cursor"
  | "claude"
  | "windsurf"
  | "codex"
  | "droid"
  | "gemini"
  | "antigravity"
  | "manual"
  | "unknown";

/** A single persisted memory entry as the daemon writes it. */
export interface MemoryEntry {
  /** Unique journal line ID (uuid or hash). */
  id: string;
  /** Session ID to group fragmented entries from the same chat session. */
  session_id?: string;
  /** Short description of the developer's goal. */
  intent: string;
  /** Approach / solution taken. */
  decision: string;
  /** Repository or project name. */
  codebase: string;
  /** Absolute project path when provided by the backend. */
  project_path?: string;
  /** Normalised IDE/agent source. */
  ide: IdeKey;
  /** ISO-8601 timestamp. */
  timestamp: string;
  /** Free-form tags (e.g. "refactor", "bugfix", "auth"). */
  tags: string[];
  /** Optional list of files touched. */
  files_touched?: string[];
  /** Hostname of the machine that captured this entry. */
  machine_name?: string;
  /** OS username that ran the IDE. */
  os_user?: string;
  /** AI model name (e.g. "claude-sonnet-4.6"). */
  agent_model?: string | null;
  /** True when added manually via the dashboard UI. */
  is_manual?: boolean;
}

/** Active filter state managed by the Timeline page. */
export interface FilterState {
  codebase: string | null;
  ide: IdeKey | null;
  tags: Set<string>;
  query: string;
  startDate: string;
  endDate: string;
}
