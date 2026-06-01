import { useEffect, useRef, useState } from "react";
import { useSettingsStore } from "./settings/useSettingsStore";

const API = "http://127.0.0.1:47474";
const STORAGE_KEY = "cortex.chat-app.manual-chat.draft.v1";
const HISTORY_KEY = "cortex.chat-app.manual-chat.history.v1";
const MAX_HISTORY_ITEMS = 24;

const DEFAULT_NORMALIZE_PROMPT =
  "You are a faithful technical translator. Translate the following text to English. Preserve ALL content, structure, bullet points, section headings, numbered lists, code blocks, and technical details exactly. Do not summarize, compress, or omit any information. Do not add commentary. Output ONLY the translated text.";
const DEFAULT_ANSWER_TRANSLATE_PROMPT =
  "You are a precise technical translator for developer chat answers. Translate the assistant answer into {{origin_language}}. Preserve code blocks, inline code, file paths, commands, API names, identifiers, markdown structure, and technical terminology exactly when translating them would reduce correctness. Do not explain, summarize, or add commentary. Output ONLY the translated answer.";

const PROFILE_OPTIONS = {
  custom: {
    label: "Custom",
    description: "Any browser app or workflow.",
    defaultApp: "",
    intro:
      "You are helping with a browser app workflow. Preserve the user's intent, app-specific labels, and any important formatting.",
    accent: "zinc",
  },
  office: {
    label: "Microsoft Office",
    description: "Docs, slides, email, spreadsheets.",
    defaultApp: "Microsoft Word",
    intro:
      "You are helping with a Microsoft Office workflow. Preserve wording, names, dates, bullets, tables, and document structure.",
    accent: "sky",
  },
  video: {
    label: "Video Editing",
    description: "Premiere, Resolve, captions, shot lists.",
    defaultApp: "Premiere Pro / DaVinci Resolve",
    intro:
      "You are helping with a video editing workflow. Preserve timecodes, shot names, clip labels, captions, and technical terms.",
    accent: "amber",
  },
  ai: {
    label: "AI Project App",
    description: "Prompts, evals, agent steps, notebooks.",
    defaultApp: "Custom AI workspace",
    intro:
      "You are helping with an AI project app workflow. Preserve prompts, model names, tool names, evals, JSON, and task structure exactly when needed.",
    accent: "emerald",
  },
  software: {
    label: "Software Dev",
    description: "Specs, code, PRs, docs.",
    defaultApp: "Code editor / CLI",
    intro:
      "You are helping with software development. Preserve identifiers, commands, file paths, and code blocks exactly.",
    accent: "violet",
  },
} as const;

const PROFILE_KEYS = Object.keys(PROFILE_OPTIONS) as Array<keyof typeof PROFILE_OPTIONS>;

const ORIGIN_LANGUAGE_OPTIONS = [
  { value: "none", label: "Not translate prompt" },
  { value: "auto", label: "Auto detect from draft" },
  { value: "english", label: "English" },
  { value: "thai", label: "Thai" },
  { value: "japanese", label: "Japanese" },
  { value: "chinese", label: "Chinese" },
  { value: "korean", label: "Korean" },
  { value: "vietnamese", label: "Vietnamese" },
  { value: "indonesian", label: "Indonesian" },
  { value: "spanish", label: "Spanish" },
  { value: "french", label: "French" },
  { value: "german", label: "German" },
  { value: "portuguese", label: "Portuguese" },
  { value: "russian", label: "Russian" },
  { value: "arabic", label: "Arabic" },
  { value: "hindi", label: "Hindi" },
] as const;

type ProfileKey = keyof typeof PROFILE_OPTIONS;
type NormalizeMode = "auto" | "always" | "off";
type OriginLanguage = (typeof ORIGIN_LANGUAGE_OPTIONS)[number]["value"];
type NoticeTone = "info" | "success" | "warn";
type BusyAction = "prepare" | "translate" | null;

interface ComposerState {
  profile: ProfileKey;
  sourceApp: string;
  projectLabel: string;
  objective: string;
  contextNotes: string;
  promptDraft: string;
  answerDraft: string;
  preparedPrompt: string;
  translatedAnswer: string;
  originLanguage: OriginLanguage;
  normalizeMode: NormalizeMode;
  normalizeTimeout: number;
  chunkCharLimit: number;
  normalizePrompt: string;
  translateAnswer: boolean;
  answerTranslatePrompt: string;
  thinkMode: boolean;
  activeSessionId: string;
}

interface SessionRecord extends ComposerState {
  id: string;
  createdAt: number;
  updatedAt: number;
}

interface NoticeState {
  tone: NoticeTone;
  text: string;
}

interface TextTransformPayload {
  text: string;
  timeout_seconds: number;
  system_prompt: string;
  think_mode: boolean;
}

const INITIAL_STATE: ComposerState = {
  profile: "custom",
  sourceApp: "",
  projectLabel: "",
  objective: "",
  contextNotes: "",
  promptDraft: "",
  answerDraft: "",
  preparedPrompt: "",
  translatedAnswer: "",
  originLanguage: "auto",
  normalizeMode: "auto",
  normalizeTimeout: 30,
  chunkCharLimit: 800,
  normalizePrompt: DEFAULT_NORMALIZE_PROMPT,
  translateAnswer: true,
  answerTranslatePrompt: DEFAULT_ANSWER_TRANSLATE_PROMPT,
  thinkMode: false,
  activeSessionId: createSessionId(),
};

function createSessionId() {
  return Date.now().toString(36) + Math.random().toString(36).slice(2, 8);
}

function clampNumber(value: unknown, min: number, max: number, fallback: number) {
  const parsed = Number(value);
  if (!Number.isFinite(parsed)) return fallback;
  return Math.max(min, Math.min(max, Math.round(parsed)));
}

function parseStoredJSON<T>(key: string): T | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) return null;
    return JSON.parse(raw) as T;
  } catch {
    return null;
  }
}

function writeStoredJSON(key: string, value: unknown) {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Ignore local storage quota and privacy failures.
  }
}

function normalizeProfile(value: unknown): ProfileKey {
  return PROFILE_KEYS.includes(value as ProfileKey) ? (value as ProfileKey) : "custom";
}

function normalizeOriginLanguage(value: unknown): OriginLanguage {
  const allowed = ORIGIN_LANGUAGE_OPTIONS.map((option) => option.value);
  return allowed.includes(value as OriginLanguage) ? (value as OriginLanguage) : "auto";
}

function normalizeMode(value: unknown): NormalizeMode {
  return value === "always" || value === "off" ? value : "auto";
}

function defaultComposerState(): ComposerState {
  return {
    ...INITIAL_STATE,
    activeSessionId: createSessionId(),
  };
}

function loadComposerState(): ComposerState {
  const stored = parseStoredJSON<Partial<ComposerState>>(STORAGE_KEY);
  const base = defaultComposerState();
  if (!stored) return base;

  return {
    ...base,
    profile: normalizeProfile(stored.profile),
    sourceApp: String(stored.sourceApp ?? ""),
    projectLabel: String(stored.projectLabel ?? ""),
    objective: String(stored.objective ?? ""),
    contextNotes: String(stored.contextNotes ?? ""),
    promptDraft: String(stored.promptDraft ?? ""),
    answerDraft: String(stored.answerDraft ?? ""),
    preparedPrompt: String(stored.preparedPrompt ?? ""),
    translatedAnswer: String(stored.translatedAnswer ?? ""),
    originLanguage: normalizeOriginLanguage(stored.originLanguage),
    normalizeMode: normalizeMode(stored.normalizeMode),
    normalizeTimeout: clampNumber(stored.normalizeTimeout, 5, 120, base.normalizeTimeout),
    chunkCharLimit: clampNumber(stored.chunkCharLimit, 200, 16000, base.chunkCharLimit),
    normalizePrompt: String(stored.normalizePrompt ?? DEFAULT_NORMALIZE_PROMPT),
    translateAnswer: stored.translateAnswer !== false,
    answerTranslatePrompt: String(stored.answerTranslatePrompt ?? DEFAULT_ANSWER_TRANSLATE_PROMPT),
    thinkMode: stored.thinkMode === true,
    activeSessionId: String(stored.activeSessionId ?? base.activeSessionId),
  };
}

function loadHistory(): SessionRecord[] {
  const stored = parseStoredJSON<SessionRecord[]>(HISTORY_KEY);
  if (!Array.isArray(stored)) return [];
  return stored
    .filter((item) => item && typeof item.id === "string")
    .slice(0, MAX_HISTORY_ITEMS)
    .sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0));
}

function isLikelyEnglish(text: string) {
  const value = String(text || "");
  if (!value) return true;
  let ascii = 0;
  for (let index = 0; index < value.length; index += 1) {
    if (value.charCodeAt(index) <= 127) ascii += 1;
  }
  return ascii / value.length > 0.85;
}

function detectOriginLanguage(text: string): OriginLanguage {
  const value = String(text || "").trim();
  if (!value) return "english";
  if (/[\u0E00-\u0E7F]/.test(value)) return "thai";
  if (/[\u3040-\u30FF]/.test(value)) return "japanese";
  if (/[\u4E00-\u9FFF]/.test(value)) return "chinese";
  if (/[\uAC00-\uD7AF]/.test(value)) return "korean";
  if (/[\u0400-\u04FF]/.test(value)) return "russian";
  if (/[\u0600-\u06FF]/.test(value)) return "arabic";
  if (/[\u0900-\u097F]/.test(value)) return "hindi";
  return isLikelyEnglish(value) ? "english" : "english";
}

function resolveOriginLanguage(text: string, configured: OriginLanguage) {
  if (configured === "none") return "none";
  if (configured !== "auto") return configured;
  return detectOriginLanguage(text);
}

function splitIntoChunks(text: string, charLimit: number) {
  const limit = Math.max(200, charLimit || 800);
  const source = String(text || "").trim();
  if (!source) return [""];
  if (source.length <= limit) return [source];

  const chunks: string[] = [];
  let current = "";
  const paragraphs = source.split(/\n\n+/);
  paragraphs.forEach((paragraph) => {
    const lines = String(paragraph || "").split("\n");
    lines.forEach((line) => {
      const candidate = current ? `${current}\n${line}` : line;
      if (candidate.length > limit && current.length > 0) {
        chunks.push(current.trim());
        current = line;
      } else {
        current = candidate;
      }
    });
    current += "\n";
  });

  if (current.trim()) chunks.push(current.trim());
  return chunks.filter(Boolean);
}

function expandPromptTemplate(template: string, vars: Record<string, string>) {
  let value = String(template || "");
  Object.keys(vars).forEach((key) => {
    const pattern = new RegExp(`{{\\s*${key}\\s*}}`, "g");
    value = value.replace(pattern, String(vars[key] ?? ""));
  });
  return value;
}

function profileMeta(profile: ProfileKey) {
  return PROFILE_OPTIONS[profile];
}

function toTagSegment(value: string) {
  return value
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48);
}

function buildPrompt(composer: ComposerState) {
  const meta = profileMeta(composer.profile);
  const sections = [
    meta.intro,
    composer.sourceApp.trim() ? `Source app: ${composer.sourceApp.trim()}` : "",
    composer.projectLabel.trim() ? `Project / workspace: ${composer.projectLabel.trim()}` : "",
    composer.objective.trim() ? `Goal: ${composer.objective.trim()}` : "",
    composer.contextNotes.trim() ? `Context / constraints:\n${composer.contextNotes.trim()}` : "",
    composer.promptDraft.trim() ? `Request:\n${composer.promptDraft.trim()}` : "",
  ].filter(Boolean);

  return sections.join("\n\n").trim();
}

function restoreComposer(record: SessionRecord): ComposerState {
  const { id, createdAt, updatedAt, ...composer } = record;
  void id;
  void createdAt;
  void updatedAt;
  return composer;
}

function sessionTitle(record: SessionRecord) {
  return (
    record.projectLabel.trim() ||
    record.sourceApp.trim() ||
    record.objective.trim().split("\n")[0].trim() ||
    record.promptDraft.trim().split("\n")[0].trim() ||
    "Manual session"
  );
}

function sessionStatus(record: SessionRecord) {
  if (record.translatedAnswer.trim()) return "translated";
  if (record.answerDraft.trim()) return "answered";
  if (record.preparedPrompt.trim()) return "prepared";
  return "draft";
}

function statusLabel(record: SessionRecord) {
  const status = sessionStatus(record);
  if (status === "translated") return "Ready";
  if (status === "answered") return "Answer pasted";
  if (status === "prepared") return "Waiting answer";
  return "Draft";
}

function statusClass(record: SessionRecord) {
  const status = sessionStatus(record);
  if (status === "translated") return "bg-emerald-500/15 text-emerald-300 border-emerald-500/25";
  if (status === "answered") return "bg-sky-500/15 text-sky-300 border-sky-500/25";
  if (status === "prepared") return "bg-amber-500/15 text-amber-300 border-amber-500/25";
  return "bg-zinc-500/15 text-zinc-400 border-zinc-500/25";
}

function profileTone(profile: ProfileKey) {
  const accent = profileMeta(profile).accent;
  if (accent === "sky") return "bg-sky-500/15 text-sky-300 border-sky-500/25";
  if (accent === "amber") return "bg-amber-500/15 text-amber-300 border-amber-500/25";
  if (accent === "emerald") return "bg-emerald-500/15 text-emerald-300 border-emerald-500/25";
  if (accent === "violet") return "bg-violet-500/15 text-violet-300 border-violet-500/25";
  return "bg-zinc-500/15 text-zinc-300 border-zinc-500/25";
}

function upsertHistoryItem(history: SessionRecord[], record: SessionRecord) {
  const rest = history.filter((item) => item.id !== record.id);
  return [record, ...rest]
    .sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0))
    .slice(0, MAX_HISTORY_ITEMS);
}

async function runTextTransform(payload: TextTransformPayload) {
  const controller = new AbortController();
  const timeoutMs = Math.max(1000, payload.timeout_seconds * 1000);
  const timer = window.setTimeout(() => controller.abort(), timeoutMs);

  try {
    const response = await fetch(`${API}/api/chat/normalize`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
      signal: controller.signal,
    });

    const bodyText = await response.text();
    let body: { normalized?: string; error?: string } | null = null;
    try {
      body = bodyText ? (JSON.parse(bodyText) as { normalized?: string; error?: string }) : null;
    } catch {
      body = null;
    }

    if (!response.ok) {
      throw new Error(body?.error || `HTTP ${response.status}`);
    }

    return typeof body?.normalized === "string" && body.normalized.trim() ? body.normalized : payload.text;
  } catch (error) {
    if (typeof error === "object" && error && "name" in error && (error as { name?: string }).name === "AbortError") {
      throw new Error(`Request timed out after ${payload.timeout_seconds}s`);
    }
    throw error;
  } finally {
    window.clearTimeout(timer);
  }
}

async function normalizePromptText(composer: ComposerState, sourceText: string) {
  if (composer.normalizeMode === "off") return sourceText;
  if (composer.normalizeMode === "auto" && isLikelyEnglish(sourceText)) return sourceText;

  const chunks = splitIntoChunks(sourceText, composer.chunkCharLimit);
  if (chunks.length === 1) {
    return runTextTransform({
      text: sourceText,
      timeout_seconds: composer.normalizeTimeout,
      system_prompt: composer.normalizePrompt.trim() || DEFAULT_NORMALIZE_PROMPT,
      think_mode: composer.thinkMode,
    });
  }

  const results: string[] = [];
  for (const chunk of chunks) {
    try {
      const transformed = await runTextTransform({
        text: chunk,
        timeout_seconds: composer.normalizeTimeout,
        system_prompt: composer.normalizePrompt.trim() || DEFAULT_NORMALIZE_PROMPT,
        think_mode: composer.thinkMode,
      });
      results.push(transformed);
    } catch {
      results.push(chunk);
    }
  }

  return results.join(" ").trim();
}

async function translateAnswerText(composer: ComposerState, answerText: string) {
  if (!composer.translateAnswer) return answerText;

  const originLanguage = resolveOriginLanguage(
    composer.promptDraft || composer.objective || composer.contextNotes || answerText,
    composer.originLanguage,
  );

  if (!originLanguage || originLanguage === "none" || originLanguage === "english") {
    return answerText;
  }

  const template = composer.answerTranslatePrompt.trim() || DEFAULT_ANSWER_TRANSLATE_PROMPT;
  const systemPrompt = expandPromptTemplate(template, {
    origin_language: originLanguage,
  });
  const payload = [
    `Target language: ${originLanguage}`,
    "",
    "Original user prompt:",
    composer.promptDraft || composer.objective || composer.contextNotes || composer.preparedPrompt || "",
    "",
    "Assistant answer:",
    answerText,
  ].join("\n");

  return runTextTransform({
    text: payload,
    timeout_seconds: composer.normalizeTimeout,
    system_prompt: systemPrompt,
    think_mode: composer.thinkMode,
  });
}

function Switch({ checked, onChange }: { checked: boolean; onChange: (value: boolean) => void }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      onClick={() => onChange(!checked)}
      className={[
        "relative inline-flex h-6 w-11 items-center rounded-full border border-transparent transition-colors",
        checked ? "bg-accent" : "bg-zinc-700",
      ].join(" ")}
    >
      <span
        className={[
          "inline-block h-4 w-4 rounded-full bg-white shadow-sm transition-transform",
          checked ? "translate-x-6" : "translate-x-1",
        ].join(" ")}
      />
    </button>
  );
}

function SessionCard({
  record,
  active,
  onLoad,
  onCopyPrompt,
  onCopyAnswer,
  onDelete,
}: {
  record: SessionRecord;
  active: boolean;
  onLoad: (record: SessionRecord) => void;
  onCopyPrompt: (record: SessionRecord) => void;
  onCopyAnswer: (record: SessionRecord) => void;
  onDelete: (id: string) => void;
}) {
  return (
    <div
      className={[
        "group w-full rounded-2xl border p-3 text-left transition-colors shadow-card",
        active ? "border-accent/35 bg-accent-muted" : "border-border bg-surface-2 hover:bg-surface-3 hover:border-zinc-600",
      ].join(" ")}
    >
      <button type="button" onClick={() => onLoad(record)} className="w-full text-left">
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2 flex-wrap">
              <span className={`text-[10px] font-semibold px-2 py-0.5 rounded-full border ${profileTone(record.profile)}`}>
                {profileMeta(record.profile).label}
              </span>
              <span className={`text-[10px] font-semibold px-2 py-0.5 rounded-full border ${statusClass(record)}`}>
                {statusLabel(record)}
              </span>
            </div>
            <div className="mt-2 min-w-0">
              <p className="text-[13px] font-medium text-zinc-100 truncate">{sessionTitle(record)}</p>
              <p className="mt-1 min-h-[2.5rem] overflow-hidden text-[11px] leading-relaxed text-zinc-500">
                {record.sourceApp.trim() || "No app selected"}
                {record.sourceApp.trim() && record.projectLabel.trim() ? " / " : ""}
                {record.projectLabel.trim()}
              </p>
            </div>
          </div>
          <span className="shrink-0 text-[10px] text-zinc-600 font-mono">{new Date(record.updatedAt).toLocaleTimeString()}</span>
        </div>
      </button>

      <div className="mt-3 flex flex-wrap gap-2">
        <button
          type="button"
          onClick={(event) => {
            event.stopPropagation();
            onCopyPrompt(record);
          }}
          className="rounded-full border border-border bg-surface-1 px-2.5 py-1 text-[10px] font-medium text-zinc-300 hover:text-zinc-100 hover:border-zinc-500 transition-colors"
        >
          Copy prompt
        </button>
        <button
          type="button"
          onClick={(event) => {
            event.stopPropagation();
            onCopyAnswer(record);
          }}
          className="rounded-full border border-border bg-surface-1 px-2.5 py-1 text-[10px] font-medium text-zinc-300 hover:text-zinc-100 hover:border-zinc-500 transition-colors"
        >
          Copy answer
        </button>
        <button
          type="button"
          onClick={(event) => {
            event.stopPropagation();
            onDelete(record.id);
          }}
          className="ml-auto rounded-full border border-border bg-surface-1 px-2.5 py-1 text-[10px] font-medium text-zinc-500 hover:text-red-300 hover:border-red-500/30 transition-colors"
        >
          Delete
        </button>
      </div>
    </div>
  );
}

export default function ManualChatPage() {
  const loadedSettingsRef = useRef(false);
  const [composer, setComposer] = useState<ComposerState>(() => loadComposerState());
  const [history, setHistory] = useState<SessionRecord[]>(() => loadHistory());
  const [notice, setNotice] = useState<NoticeState | null>(null);
  const [busyAction, setBusyAction] = useState<BusyAction>(null);
  const [savingMemory, setSavingMemory] = useState(false);
  const [selectedHistoryId, setSelectedHistoryId] = useState<string | null>(() => {
    const stored = parseStoredJSON<Partial<ComposerState>>(STORAGE_KEY);
    return stored?.activeSessionId ? String(stored.activeSessionId) : null;
  });
  const [advancedOpen, setAdvancedOpen] = useState(false);

  const {
    defaultGlobalModel,
    defaultProvider,
    isLoading: routingLoading,
    saveMessage: routingNotice,
    loadSettings,
  } = useSettingsStore();

  useEffect(() => {
    if (loadedSettingsRef.current) return;
    loadedSettingsRef.current = true;
    void loadSettings();
  }, [loadSettings]);

  useEffect(() => {
    writeStoredJSON(STORAGE_KEY, composer);
  }, [composer]);

  useEffect(() => {
    writeStoredJSON(HISTORY_KEY, history);
  }, [history]);

  useEffect(() => {
    if (!notice) return undefined;
    const timeout = window.setTimeout(() => setNotice(null), notice.tone === "warn" ? 6500 : 4000);
    return () => window.clearTimeout(timeout);
  }, [notice]);

  const promptPreview = buildPrompt(composer);
  const stats = {
    sessions: history.length,
    prepared: history.filter((item) => item.preparedPrompt.trim().length > 0).length,
    answered: history.filter((item) => item.translatedAnswer.trim().length > 0).length,
  };

  const setField = <K extends keyof ComposerState>(key: K, value: ComposerState[K]) => {
    setComposer((current) => ({ ...current, [key]: value }));
  };

  const announce = (text: string, tone: NoticeTone = "info") => {
    setNotice({ text, tone });
  };

  const saveRecord = (partial: Partial<SessionRecord>) => {
    const now = Date.now();
    const existing = history.find((item) => item.id === composer.activeSessionId);
    const record: SessionRecord = {
      ...composer,
      ...partial,
      id: composer.activeSessionId,
      createdAt: existing?.createdAt ?? now,
      updatedAt: now,
    };
    setHistory((current) => upsertHistoryItem(current, record));
    setSelectedHistoryId(record.id);
    return record;
  };

  const preparePrompt = async () => {
    const sourceText = buildPrompt(composer);
    if (!sourceText.trim()) {
      announce("Add a prompt or context before preparing.", "warn");
      return;
    }

    setBusyAction("prepare");
    try {
      const preparedPrompt = await normalizePromptText(composer, sourceText);
      setComposer((current) => ({
        ...current,
        preparedPrompt,
        translatedAnswer: "",
      }));
      saveRecord({ preparedPrompt, translatedAnswer: "" });
      announce(preparedPrompt !== sourceText ? "Prepared and compressed the prompt." : "Prompt prepared.", "success");
    } catch (error) {
      const preparedPrompt = sourceText;
      setComposer((current) => ({
        ...current,
        preparedPrompt,
        translatedAnswer: "",
      }));
      saveRecord({ preparedPrompt, translatedAnswer: "" });
      announce(`Preparation failed, but the prompt is still ready: ${error instanceof Error ? error.message : String(error)}`, "warn");
    } finally {
      setBusyAction(null);
    }
  };

  const translateAnswer = async () => {
    const answerText = composer.answerDraft.trim();
    if (!answerText) {
      announce("Paste an agent answer first.", "warn");
      return;
    }

    setBusyAction("translate");
    try {
      const translatedAnswer = await translateAnswerText(composer, answerText);
      setComposer((current) => ({ ...current, translatedAnswer }));
      saveRecord({ translatedAnswer });
      announce(translatedAnswer !== answerText ? "Answer translated." : "Answer saved without translation.", "success");
    } catch (error) {
      const translatedAnswer = answerText;
      setComposer((current) => ({ ...current, translatedAnswer }));
      saveRecord({ translatedAnswer });
      announce(`Translation skipped: ${error instanceof Error ? error.message : String(error)}`, "warn");
    } finally {
      setBusyAction(null);
    }
  };

  const copyToClipboard = async (text: string, successMessage: string) => {
    const value = text.trim();
    if (!value) {
      announce("Nothing to copy yet.", "warn");
      return;
    }

    try {
      if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
        await navigator.clipboard.writeText(value);
      } else {
        const textarea = document.createElement("textarea");
        textarea.value = value;
        textarea.setAttribute("readonly", "true");
        textarea.style.position = "fixed";
        textarea.style.left = "-9999px";
        document.body.appendChild(textarea);
        textarea.select();
        const copied = document.execCommand("copy");
        document.body.removeChild(textarea);
        if (!copied) throw new Error("Clipboard copy command was rejected.");
      }
      announce(successMessage, "success");
    } catch (error) {
      announce(`Clipboard unavailable: ${error instanceof Error ? error.message : String(error)}`, "warn");
    }
  };

  const handleLoadSession = (record: SessionRecord) => {
    setComposer(restoreComposer(record));
    setSelectedHistoryId(record.id);
    announce(`Loaded ${sessionTitle(record)}.`, "info");
  };

  const handleDeleteSession = (id: string) => {
    setHistory((current) => current.filter((item) => item.id !== id));
    if (selectedHistoryId === id) {
      setSelectedHistoryId(null);
    }
    announce("Session deleted.", "info");
  };

  const startNewSession = () => {
    const nextActiveId = createSessionId();
    setComposer((current) => ({
      ...current,
      promptDraft: "",
      answerDraft: "",
      preparedPrompt: "",
      translatedAnswer: "",
      activeSessionId: nextActiveId,
    }));
    setSelectedHistoryId(null);
    announce("Started a new manual session.", "success");
  };

  const resetDraft = () => {
    setComposer((current) => ({
      ...current,
      sourceApp: "",
      projectLabel: "",
      objective: "",
      contextNotes: "",
      promptDraft: "",
      answerDraft: "",
      preparedPrompt: "",
      translatedAnswer: "",
      activeSessionId: createSessionId(),
    }));
    setSelectedHistoryId(null);
    announce("Draft cleared.", "info");
  };

  const clearHistory = () => {
    if (!history.length) return;
    if (!window.confirm(`Delete ${history.length} saved manual session(s)?`)) return;
    setHistory([]);
    setSelectedHistoryId(null);
    announce("History cleared.", "info");
  };

  const saveToMemory = async () => {
    const intent = (composer.preparedPrompt || buildPrompt(composer)).trim();
    const decision = (composer.translatedAnswer || composer.answerDraft).trim();

    if (!intent) {
      announce("Prepare a prompt before saving to Cortex memory.", "warn");
      return;
    }

    if (!decision) {
      announce("Paste or translate an answer before saving to Cortex memory.", "warn");
      return;
    }

    const tags = [
      "manual-chat",
      "channel:manual",
      `profile:${composer.profile}`,
      composer.sourceApp.trim() ? `source_app:${toTagSegment(composer.sourceApp)}` : "",
      composer.projectLabel.trim() ? `project:${toTagSegment(composer.projectLabel)}` : "",
    ].filter(Boolean);

    setSavingMemory(true);
    try {
      const response = await fetch(`${API}/api/memory/manual`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          intent,
          decision,
          project_path: "",
          files_touched: [],
          tags,
          tool_calls: [],
          source_ide: "manual",
          agent_model: defaultGlobalModel || null,
        }),
      });

      if (!response.ok) {
        throw new Error(await response.text().catch(() => response.statusText));
      }

      announce("Saved to Cortex memory.", "success");
    } catch (error) {
      announce(`Memory save failed: ${error instanceof Error ? error.message : String(error)}`, "warn");
    } finally {
      setSavingMemory(false);
    }
  };

  const currentModelSummary = routingLoading
    ? "Loading current routing..."
    : `${defaultProvider.toUpperCase()} / ${defaultGlobalModel || "Not set"}`;
  const routingStatusMessage = routingNotice
    ? routingNotice === "Failed to fetch"
      ? "Backend offline. Start cortex-sync or CortexDaemon to load live routing details."
      : routingNotice
    : null;

  return (
    <div className="relative min-h-full overflow-hidden bg-surface-0 text-zinc-100 animate-fade-in">
      <div className="pointer-events-none absolute inset-0 bg-[radial-gradient(circle_at_10%_10%,rgba(124,106,247,0.16),transparent_24%),radial-gradient(circle_at_90%_0%,rgba(34,197,94,0.12),transparent_20%),radial-gradient(circle_at_70%_80%,rgba(245,158,11,0.10),transparent_20%)]" />
      <div className="relative mx-auto w-full max-w-[1600px] space-y-5 px-3 py-4 sm:px-5 sm:py-5 lg:px-6">
        <header className="relative overflow-hidden rounded-[28px] border border-border bg-surface-1/90 shadow-card-hover backdrop-blur-sm">
          <div className="absolute inset-0 bg-[linear-gradient(135deg,rgba(124,106,247,0.12),transparent_40%,rgba(14,165,233,0.05))]" />
          <div className="relative p-4 sm:p-6">
            <div className="flex flex-wrap items-start justify-between gap-4">
              <div className="max-w-3xl space-y-3">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="rounded-full border border-accent/25 bg-accent-muted px-3 py-1 text-[10px] font-semibold uppercase tracking-[0.26em] text-accent">
                    Manual Channel
                  </span>
                  <span className={`rounded-full border px-3 py-1 text-[10px] font-semibold uppercase tracking-[0.22em] ${profileTone(composer.profile)}`}>
                    {profileMeta(composer.profile).label}
                  </span>
                  <span className="rounded-full border border-border bg-surface-2 px-3 py-1 text-[10px] font-mono uppercase tracking-[0.2em] text-zinc-400">
                    {stats.sessions} sessions
                  </span>
                </div>
                <div>
                  <h1 className="text-2xl font-semibold tracking-tight text-zinc-50 sm:text-[2rem]">
                    Manual Chat Studio
                  </h1>
                  <p className="mt-2 max-w-3xl text-[13px] leading-relaxed text-zinc-400">
                    A web-first copy-paste workspace for Office, video, AI project apps, and other non-IDE tools.
                    Build a clean prompt, prepare it through the local translator, paste the answer back here, and keep
                    the whole exchange organized across mobile and desktop browsers.
                  </p>
                </div>
              </div>

              <div className="grid w-full gap-2 sm:grid-cols-3 lg:w-auto lg:min-w-[270px]">
                {[
                  { label: "Sessions", value: stats.sessions },
                  { label: "Prepared", value: stats.prepared },
                  { label: "Answered", value: stats.answered },
                ].map((stat) => (
                  <div key={stat.label} className="rounded-2xl border border-border bg-surface-2/85 px-4 py-3 shadow-inner">
                    <div className="text-[10px] uppercase tracking-[0.2em] text-zinc-500">{stat.label}</div>
                    <div className="mt-2 text-2xl font-semibold text-zinc-100">{stat.value}</div>
                  </div>
                ))}
              </div>
            </div>

            <div className="mt-5 grid gap-3 sm:grid-cols-2 xl:grid-cols-5">
              {PROFILE_KEYS.map((profileKey) => {
                const meta = profileMeta(profileKey);
                const selected = composer.profile === profileKey;
                return (
                  <button
                    key={profileKey}
                    type="button"
                    onClick={() => {
                      setComposer((current) => ({
                        ...current,
                        profile: profileKey,
                        sourceApp: current.sourceApp.trim() ? current.sourceApp : meta.defaultApp,
                      }));
                    }}
                    className={[
                      "group rounded-2xl border p-4 text-left transition-all",
                      selected
                        ? "border-accent/35 bg-accent-muted shadow-glow"
                        : "border-border bg-surface-2/80 hover:border-zinc-500 hover:bg-surface-3",
                    ].join(" ")}
                  >
                    <div className="flex items-start justify-between gap-3">
                      <div>
                        <div className="flex items-center gap-2">
                          <span className={[
                            "h-2.5 w-2.5 rounded-full",
                            meta.accent === "sky"
                              ? "bg-sky-400"
                              : meta.accent === "amber"
                                ? "bg-amber-400"
                                : meta.accent === "emerald"
                                  ? "bg-emerald-400"
                                  : meta.accent === "violet"
                                    ? "bg-violet-400"
                                    : "bg-zinc-400",
                          ].join(" ")} />
                          <span className={selected ? "text-accent" : "text-zinc-100"}>{meta.label}</span>
                        </div>
                        <p className="mt-2 text-[11px] leading-relaxed text-zinc-500">{meta.description}</p>
                      </div>
                      {selected && (
                        <span className="rounded-full border border-accent/25 bg-accent/15 px-2 py-0.5 text-[10px] font-semibold uppercase tracking-[0.18em] text-accent">
                          Active
                        </span>
                      )}
                    </div>
                  </button>
                );
              })}
            </div>

            {notice && (
              <div className={[
                "mt-5 rounded-2xl border px-4 py-3 text-[12px] leading-relaxed",
                notice.tone === "success"
                  ? "border-emerald-500/20 bg-emerald-500/10 text-emerald-200"
                  : notice.tone === "warn"
                    ? "border-amber-500/20 bg-amber-500/10 text-amber-200"
                    : "border-border bg-surface-2 text-zinc-300",
              ].join(" ")}>
                {notice.text}
              </div>
            )}
          </div>
        </header>

        <div className="grid gap-5 xl:grid-cols-[minmax(0,1.35fr)_minmax(340px,0.78fr)]">
          <div className="space-y-5 min-w-0">
            <section className="rounded-[26px] border border-border bg-surface-1 shadow-card-hover overflow-hidden">
              <div className="flex items-center justify-between gap-4 border-b border-border px-4 py-4 sm:px-5">
                <div>
                  <h2 className="text-[15px] font-semibold text-zinc-100">Prompt Composer</h2>
                  <p className="mt-1 text-[12px] text-zinc-500">
                    Compose a clean manual prompt, then compress it for copy-paste.
                  </p>
                </div>
                <div className="hidden items-center gap-2 text-[11px] text-zinc-500 sm:flex">
                  <span className="rounded-full border border-border bg-surface-2 px-2.5 py-1 font-mono">
                    Ctrl/Cmd + Enter
                  </span>
                  <span className="rounded-full border border-border bg-surface-2 px-2.5 py-1 font-mono">
                    Prepare
                  </span>
                </div>
              </div>

              <div className="space-y-4 p-4 sm:p-5">
                <div className="grid gap-4 md:grid-cols-2">
                  <label className="space-y-2">
                    <span className="text-[11px] font-semibold uppercase tracking-[0.22em] text-zinc-500">App / tool</span>
                    <input
                      type="text"
                      value={composer.sourceApp}
                      onChange={(event) => setField("sourceApp", event.target.value)}
                      placeholder={profileMeta(composer.profile).defaultApp || "Microsoft Word, Premiere Pro, Notion"}
                      className="w-full rounded-2xl border border-border bg-surface-3 px-4 py-3 text-[13px] text-zinc-100 outline-none transition-colors placeholder:text-zinc-600 focus:border-accent/45 focus:ring-1 focus:ring-accent/20"
                    />
                  </label>
                  <label className="space-y-2">
                    <span className="text-[11px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Project / workspace</span>
                    <input
                      type="text"
                      value={composer.projectLabel}
                      onChange={(event) => setField("projectLabel", event.target.value)}
                      placeholder="Q3 pitch deck, client workshop, AI demo"
                      className="w-full rounded-2xl border border-border bg-surface-3 px-4 py-3 text-[13px] text-zinc-100 outline-none transition-colors placeholder:text-zinc-600 focus:border-accent/45 focus:ring-1 focus:ring-accent/20"
                    />
                  </label>
                </div>

                <label className="space-y-2 block">
                  <span className="text-[11px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Task objective</span>
                  <textarea
                    value={composer.objective}
                    onChange={(event) => setField("objective", event.target.value)}
                    rows={3}
                    placeholder="What should the external app or agent do?"
                    className="w-full rounded-2xl border border-border bg-surface-3 px-4 py-3 text-[13px] leading-relaxed text-zinc-100 outline-none transition-colors placeholder:text-zinc-600 focus:border-accent/45 focus:ring-1 focus:ring-accent/20"
                  />
                </label>

                <label className="space-y-2 block">
                  <span className="text-[11px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Context / constraints</span>
                  <textarea
                    value={composer.contextNotes}
                    onChange={(event) => setField("contextNotes", event.target.value)}
                    rows={4}
                    placeholder="Preserve brand names, keep numbers exact, avoid changing timestamps, and so on."
                    className="w-full rounded-2xl border border-border bg-surface-3 px-4 py-3 text-[13px] leading-relaxed text-zinc-100 outline-none transition-colors placeholder:text-zinc-600 focus:border-accent/45 focus:ring-1 focus:ring-accent/20"
                  />
                </label>

                <label className="space-y-2 block">
                  <span className="text-[11px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Request draft</span>
                  <textarea
                    value={composer.promptDraft}
                    onChange={(event) => setField("promptDraft", event.target.value)}
                    onKeyDown={(event) => {
                      if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
                        event.preventDefault();
                        void preparePrompt();
                      }
                    }}
                    rows={7}
                    placeholder={profileMeta(composer.profile).intro}
                    className="w-full rounded-2xl border border-border bg-surface-3 px-4 py-3 text-[13px] leading-relaxed text-zinc-100 outline-none transition-colors placeholder:text-zinc-600 focus:border-accent/45 focus:ring-1 focus:ring-accent/20"
                  />
                </label>

                <div className="flex flex-wrap gap-2 pt-1">
                  <button
                    type="button"
                    onClick={() => void preparePrompt()}
                    disabled={busyAction === "prepare"}
                    className="w-full rounded-2xl bg-accent px-4 py-2.5 text-[13px] font-semibold text-white shadow-glow transition-colors hover:bg-accent-hover disabled:opacity-60 sm:w-auto"
                  >
                    {busyAction === "prepare" ? "Preparing..." : "Prepare Prompt"}
                  </button>
                  <button
                    type="button"
                    onClick={() => void copyToClipboard(buildPrompt(composer), "Original prompt copied.")}
                    className="w-full rounded-2xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] font-semibold text-zinc-200 transition-colors hover:bg-surface-3 sm:w-auto"
                  >
                    Copy Original
                  </button>
                  <button
                    type="button"
                    onClick={() => void copyToClipboard(composer.preparedPrompt || buildPrompt(composer), "Prepared prompt copied.")}
                    className="w-full rounded-2xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] font-semibold text-zinc-200 transition-colors hover:bg-surface-3 sm:w-auto"
                  >
                    Copy Prepared
                  </button>
                  <button
                    type="button"
                    onClick={startNewSession}
                    className="w-full rounded-2xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] font-semibold text-zinc-300 transition-colors hover:bg-surface-3 sm:w-auto"
                  >
                    New Session
                  </button>
                  <button
                    type="button"
                    onClick={resetDraft}
                    className="w-full rounded-2xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] font-semibold text-zinc-400 transition-colors hover:bg-surface-3 sm:w-auto"
                  >
                    Clear Draft
                  </button>
                </div>

                <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_280px]">
                  <div>
                    <div className="mb-2 flex items-center justify-between gap-3">
                      <div>
                        <span className="text-[11px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Prepared prompt</span>
                        <p className="mt-1 text-[12px] text-zinc-500">This is what you copy into the target app.</p>
                      </div>
                    </div>
                    <textarea
                      value={composer.preparedPrompt}
                      readOnly
                      rows={13}
                      placeholder="Prepared prompt will appear here after you prepare it."
                      className="w-full rounded-2xl border border-border bg-surface-2 px-4 py-3 font-mono text-[13px] leading-relaxed text-zinc-100 outline-none placeholder:text-zinc-600"
                    />
                  </div>

                  <div className="space-y-3 rounded-3xl border border-border bg-surface-2 px-4 py-4 shadow-inner">
                    <div>
                      <p className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Shortcut</p>
                      <p className="mt-1 text-[12px] leading-relaxed text-zinc-400">Press Ctrl/Cmd + Enter to prepare the prompt.</p>
                    </div>
                    <div>
                      <p className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Current mode</p>
                      <p className="mt-1 text-[12px] leading-relaxed text-zinc-300">
                        {composer.normalizeMode === "off"
                          ? "Prompt compression disabled."
                          : composer.normalizeMode === "always"
                            ? "Always compress before copy."
                            : "Auto skip if the draft already looks English."}
                      </p>
                    </div>
                    <div>
                      <p className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Prompt length</p>
                      <p className="mt-1 text-[12px] leading-relaxed text-zinc-300">
                        {promptPreview.length} chars / chunk limit {composer.chunkCharLimit}
                      </p>
                    </div>
                  </div>
                </div>
              </div>
            </section>

            <section className="rounded-[26px] border border-border bg-surface-1 shadow-card-hover overflow-hidden">
              <div className="flex items-center justify-between gap-4 border-b border-border px-4 py-4 sm:px-5">
                <div>
                  <h2 className="text-[15px] font-semibold text-zinc-100">Answer Translator</h2>
                  <p className="mt-1 text-[12px] text-zinc-500">
                    Paste the agent or app output here, translate it back, then copy the result manually.
                  </p>
                </div>
                <div className="hidden items-center gap-2 text-[11px] text-zinc-500 sm:flex">
                  <span className="rounded-full border border-border bg-surface-2 px-2.5 py-1 font-mono">
                    Ctrl/Cmd + Enter
                  </span>
                  <span className="rounded-full border border-border bg-surface-2 px-2.5 py-1 font-mono">
                    Translate
                  </span>
                </div>
              </div>

              <div className="space-y-4 p-4 sm:p-5">
                <label className="space-y-2 block">
                  <span className="text-[11px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Agent answer</span>
                  <textarea
                    value={composer.answerDraft}
                    onChange={(event) => setField("answerDraft", event.target.value)}
                    onKeyDown={(event) => {
                      if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
                        event.preventDefault();
                        void translateAnswer();
                      }
                    }}
                    rows={7}
                    placeholder="Paste the answer from the external app or AI here."
                    className="w-full rounded-2xl border border-border bg-surface-3 px-4 py-3 text-[13px] leading-relaxed text-zinc-100 outline-none transition-colors placeholder:text-zinc-600 focus:border-accent/45 focus:ring-1 focus:ring-accent/20"
                  />
                </label>

                <div className="flex flex-wrap gap-2">
                  <button
                    type="button"
                    onClick={() => void translateAnswer()}
                    disabled={busyAction === "translate"}
                    className="w-full rounded-2xl bg-accent px-4 py-2.5 text-[13px] font-semibold text-white shadow-glow transition-colors hover:bg-accent-hover disabled:opacity-60 sm:w-auto"
                  >
                    {busyAction === "translate" ? "Translating..." : "Translate Answer"}
                  </button>
                  <button
                    type="button"
                    onClick={() => void copyToClipboard(composer.translatedAnswer || composer.answerDraft, "Answer copied.")}
                    className="w-full rounded-2xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] font-semibold text-zinc-200 transition-colors hover:bg-surface-3 sm:w-auto"
                  >
                    Copy Answer
                  </button>
                  <button
                    type="button"
                    onClick={() => void saveToMemory()}
                    disabled={savingMemory}
                    className="w-full rounded-2xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] font-semibold text-zinc-200 transition-colors hover:bg-surface-3 disabled:opacity-60 sm:w-auto"
                  >
                    {savingMemory ? "Saving..." : "Save to Cortex Memory"}
                  </button>
                  <button
                    type="button"
                    onClick={() => setField("answerDraft", "")}
                    className="w-full rounded-2xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] font-semibold text-zinc-400 transition-colors hover:bg-surface-3 sm:w-auto"
                  >
                    Clear Answer
                  </button>
                </div>

                <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_280px]">
                  <div>
                    <div className="mb-2 flex items-center justify-between gap-3">
                      <div>
                        <span className="text-[11px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Translated answer</span>
                        <p className="mt-1 text-[12px] text-zinc-500">Use this copy in the app that received the prompt.</p>
                      </div>
                    </div>
                    <textarea
                      value={composer.translatedAnswer}
                      readOnly
                      rows={13}
                      placeholder="Translated answer will appear here after translation."
                      className="w-full rounded-2xl border border-border bg-surface-2 px-4 py-3 font-mono text-[13px] leading-relaxed text-zinc-100 outline-none placeholder:text-zinc-600"
                    />
                  </div>

                  <div className="space-y-3 rounded-3xl border border-border bg-surface-2 px-4 py-4 shadow-inner">
                    <div>
                      <p className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Back translation</p>
                      <p className="mt-1 text-[12px] leading-relaxed text-zinc-400">
                        {composer.translateAnswer
                          ? `Answers are translated using ${composer.originLanguage === "none" ? "raw output mode" : composer.originLanguage}.`
                          : "Answer translation is disabled."}
                      </p>
                    </div>
                    <div>
                      <p className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Reply status</p>
                      <p className="mt-1 text-[12px] leading-relaxed text-zinc-300">
                        {composer.translatedAnswer.trim()
                          ? "Ready to paste back into the source app."
                          : "Paste a reply from the external app first."}
                      </p>
                    </div>
                  </div>
                </div>
              </div>
            </section>
          </div>

          <aside className="space-y-5 min-w-0">
            <section className="rounded-[26px] border border-border bg-surface-1 shadow-card-hover overflow-hidden">
              <div className="border-b border-border px-5 py-4">
                <h2 className="text-[15px] font-semibold text-zinc-100">Routing</h2>
                <p className="mt-1 text-[12px] text-zinc-500">
                  Manual prompts use the same local translation backend as the rest of Cortex.
                </p>
              </div>
              <div className="space-y-3 px-5 py-4 text-[12px] leading-relaxed text-zinc-400">
                <div className="rounded-2xl border border-border bg-surface-2 px-4 py-3">
                  <div className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Current model</div>
                  <div className="mt-2 text-[13px] font-medium text-zinc-100">{currentModelSummary}</div>
                </div>
                <div className="rounded-2xl border border-border bg-surface-2 px-4 py-3">
                  <div className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Use case</div>
                  <div className="mt-2 text-[13px] text-zinc-300">Office, video, AI, software, and any browser-first workflow.</div>
                </div>
                <div className="rounded-2xl border border-border bg-surface-2 px-4 py-3">
                  <div className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Backend settings</div>
                  <div className="mt-2 text-[13px] text-zinc-300">
                    Global LLM routing is managed by the shared cortex-sync backend on 127.0.0.1:47474.
                  </div>
                </div>
                {routingStatusMessage && <p>{routingStatusMessage}</p>}
              </div>
            </section>

            <section className="rounded-[26px] border border-border bg-surface-1 shadow-card-hover overflow-hidden">
              <div className="flex items-center justify-between gap-4 border-b border-border px-4 py-4 sm:px-5">
                <div>
                  <h2 className="text-[15px] font-semibold text-zinc-100">Workflow Options</h2>
                  <p className="mt-1 text-[12px] text-zinc-500">Settings borrowed from the extension model.</p>
                </div>
              </div>

              <div className="space-y-4 px-4 py-4 sm:px-5">
                <div className="space-y-3 rounded-2xl border border-border bg-surface-2 px-4 py-4">
                  <div className="flex items-start justify-between gap-4">
                    <div>
                      <p className="text-[13px] font-medium text-zinc-100">Normalize prompts</p>
                      <p className="mt-1 text-[11px] text-zinc-500">Translate or compress the draft before copying.</p>
                    </div>
                    <select
                      value={composer.normalizeMode}
                      onChange={(event) => setField("normalizeMode", event.target.value as NormalizeMode)}
                      className="rounded-xl border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-100 outline-none focus:border-accent/45"
                    >
                      <option value="auto">Auto</option>
                      <option value="always">Always</option>
                      <option value="off">Off</option>
                    </select>
                  </div>

                  <div className="flex items-start justify-between gap-4">
                    <div>
                      <p className="text-[13px] font-medium text-zinc-100">Origin prompt language</p>
                      <p className="mt-1 text-[11px] text-zinc-500">Use this to back-translate answers. Pick not translate when you want raw output.</p>
                    </div>
                    <select
                      value={composer.originLanguage}
                      onChange={(event) => setField("originLanguage", event.target.value as OriginLanguage)}
                      className="rounded-xl border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-100 outline-none focus:border-accent/45"
                    >
                      {ORIGIN_LANGUAGE_OPTIONS.map((option) => (
                        <option key={option.value} value={option.value}>
                          {option.label}
                        </option>
                      ))}
                    </select>
                  </div>

                  <div className="flex items-center justify-between gap-4">
                    <div>
                      <p className="text-[13px] font-medium text-zinc-100">Translate agent answers</p>
                      <p className="mt-1 text-[11px] text-zinc-500">Keep this on when the external app answers in English.</p>
                    </div>
                    <Switch checked={composer.translateAnswer} onChange={(value) => setField("translateAnswer", value)} />
                  </div>

                  <div className="flex items-center justify-between gap-4">
                    <div>
                      <p className="text-[13px] font-medium text-zinc-100">Thinking mode</p>
                      <p className="mt-1 text-[11px] text-zinc-500">Enable this only when the backend model expects think tags.</p>
                    </div>
                    <Switch checked={composer.thinkMode} onChange={(value) => setField("thinkMode", value)} />
                  </div>
                </div>

                <div className="grid gap-3 sm:grid-cols-2">
                  <label className="space-y-2">
                    <span className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Normalize timeout</span>
                    <input
                      type="number"
                      min={5}
                      max={120}
                      value={composer.normalizeTimeout}
                      onChange={(event) => setField("normalizeTimeout", clampNumber(event.target.value, 5, 120, composer.normalizeTimeout))}
                      className="w-full rounded-2xl border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-100 outline-none focus:border-accent/45"
                    />
                  </label>
                  <label className="space-y-2">
                    <span className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Chunk size</span>
                    <input
                      type="number"
                      min={200}
                      max={16000}
                      value={composer.chunkCharLimit}
                      onChange={(event) => setField("chunkCharLimit", clampNumber(event.target.value, 200, 16000, composer.chunkCharLimit))}
                      className="w-full rounded-2xl border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-100 outline-none focus:border-accent/45"
                    />
                  </label>
                </div>
              </div>
            </section>

            <section className="rounded-[26px] border border-border bg-surface-1 shadow-card-hover overflow-hidden">
              <button
                type="button"
                onClick={() => setAdvancedOpen((value) => !value)}
                className="flex w-full items-center justify-between gap-4 border-b border-border px-5 py-4 text-left"
              >
                <div>
                  <h2 className="text-[15px] font-semibold text-zinc-100">Advanced prompts</h2>
                  <p className="mt-1 text-[12px] text-zinc-500">Fine tune the translation behavior when needed.</p>
                </div>
                <span className="rounded-full border border-border bg-surface-2 px-2.5 py-1 text-[10px] font-semibold uppercase tracking-[0.2em] text-zinc-400">
                  {advancedOpen ? "Hide" : "Show"}
                </span>
              </button>

              {advancedOpen && (
                <div className="space-y-4 px-5 py-4">
                  <label className="space-y-2 block">
                    <span className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">System prompt for prompt compression</span>
                    <textarea
                      value={composer.normalizePrompt}
                      onChange={(event) => setField("normalizePrompt", event.target.value)}
                      rows={4}
                      className="w-full rounded-2xl border border-border bg-surface-3 px-4 py-3 text-[12px] leading-relaxed text-zinc-100 outline-none placeholder:text-zinc-600 focus:border-accent/45 focus:ring-1 focus:ring-accent/20"
                    />
                  </label>

                  <label className="space-y-2 block">
                    <span className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">System prompt for answer translation</span>
                    <textarea
                      value={composer.answerTranslatePrompt}
                      onChange={(event) => setField("answerTranslatePrompt", event.target.value)}
                      rows={4}
                      className="w-full rounded-2xl border border-border bg-surface-3 px-4 py-3 text-[12px] leading-relaxed text-zinc-100 outline-none placeholder:text-zinc-600 focus:border-accent/45 focus:ring-1 focus:ring-accent/20"
                    />
                  </label>
                </div>
              )}
            </section>

            <section className="rounded-[26px] border border-border bg-surface-1 shadow-card-hover overflow-hidden">
              <div className="flex items-center justify-between gap-4 border-b border-border px-5 py-4">
                <div>
                  <h2 className="text-[15px] font-semibold text-zinc-100">Recent sessions</h2>
                  <p className="mt-1 text-[12px] text-zinc-500">Local history only. Load a session to continue it.</p>
                </div>
                <button
                  type="button"
                  onClick={clearHistory}
                  disabled={history.length === 0}
                  className="rounded-2xl border border-border bg-surface-2 px-3 py-2 text-[12px] font-semibold text-zinc-400 transition-colors hover:bg-surface-3 disabled:opacity-50"
                >
                  Clear
                </button>
              </div>

              <div className="max-h-[34rem] space-y-2 overflow-y-auto px-3 py-3">
                {history.length === 0 ? (
                  <div className="rounded-2xl border border-dashed border-border bg-surface-2 px-4 py-8 text-center">
                    <p className="text-sm text-zinc-400">No sessions yet.</p>
                    <p className="mt-2 text-[12px] text-zinc-500">
                      Prepare your first prompt and it will appear here as a reusable session snapshot.
                    </p>
                  </div>
                ) : (
                  history.map((record) => (
                    <SessionCard
                      key={record.id}
                      record={record}
                      active={selectedHistoryId === record.id}
                      onLoad={handleLoadSession}
                      onCopyPrompt={(item) => void copyToClipboard(item.preparedPrompt || buildPrompt(item), "Session prompt copied.")}
                      onCopyAnswer={(item) => void copyToClipboard(item.translatedAnswer || item.answerDraft, "Session answer copied.")}
                      onDelete={handleDeleteSession}
                    />
                  ))
                )}
              </div>
            </section>
          </aside>
        </div>
      </div>
    </div>
  );
}