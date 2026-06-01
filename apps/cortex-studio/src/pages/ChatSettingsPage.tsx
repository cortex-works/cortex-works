import { useEffect, useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { useSettingsStore } from "./settings/useSettingsStore";

const STORAGE_KEY = "cortex.chat-app.manual-chat.draft.v1";

type NormalizeMode = "auto" | "always" | "off";
type OriginLanguage =
  | "none"
  | "auto"
  | "english"
  | "thai"
  | "japanese"
  | "chinese"
  | "korean"
  | "vietnamese"
  | "indonesian"
  | "spanish"
  | "french"
  | "german"
  | "portuguese"
  | "russian"
  | "arabic"
  | "hindi";

interface ChatSettingsState {
  normalizeMode: NormalizeMode;
  originLanguage: OriginLanguage;
  translateAnswer: boolean;
  thinkMode: boolean;
  normalizeTimeout: number;
  chunkCharLimit: number;
  normalizePrompt: string;
  answerTranslatePrompt: string;
}

const DEFAULT_NORMALIZE_PROMPT =
  "You are a faithful technical translator. Translate the following text to English. Preserve ALL content, structure, bullet points, section headings, numbered lists, code blocks, and technical details exactly. Do not summarize, compress, or omit any information. Do not add commentary. Output ONLY the translated text.";
const DEFAULT_ANSWER_TRANSLATE_PROMPT =
  "You are a precise technical translator for developer chat answers. Translate the assistant answer into {{origin_language}}. Preserve code blocks, inline code, file paths, commands, API names, identifiers, markdown structure, and technical terminology exactly when translating them would reduce correctness. Do not explain, summarize, or add commentary. Output ONLY the translated answer.";

const DEFAULT_SETTINGS: ChatSettingsState = {
  normalizeMode: "auto",
  originLanguage: "auto",
  translateAnswer: true,
  thinkMode: false,
  normalizeTimeout: 30,
  chunkCharLimit: 800,
  normalizePrompt: DEFAULT_NORMALIZE_PROMPT,
  answerTranslatePrompt: DEFAULT_ANSWER_TRANSLATE_PROMPT,
};

const ORIGIN_LANGUAGE_OPTIONS: Array<{ value: OriginLanguage; label: string }> = [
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
];

function clampNumber(value: unknown, min: number, max: number, fallback: number) {
  const parsed = Number(value);
  if (!Number.isFinite(parsed)) return fallback;
  return Math.max(min, Math.min(max, Math.round(parsed)));
}

function readStored() {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return null;
    return JSON.parse(raw) as Record<string, unknown>;
  } catch {
    return null;
  }
}

function writeStored(next: Record<string, unknown>) {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // Ignore storage failures.
  }
}

function Toggle({ checked, onChange }: { checked: boolean; onChange: (value: boolean) => void }) {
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

export default function ChatSettingsPage() {
  const [settings, setSettings] = useState<ChatSettingsState>(DEFAULT_SETTINGS);
  const [saveNote, setSaveNote] = useState<string | null>(null);

  const {
    defaultGlobalModel,
    defaultProvider,
    isLoading: routingLoading,
    loadSettings,
  } = useSettingsStore();

  useEffect(() => {
    void loadSettings();
  }, [loadSettings]);

  useEffect(() => {
    const stored = readStored();
    if (!stored) return;

    setSettings({
      normalizeMode: stored.normalizeMode === "always" || stored.normalizeMode === "off" ? (stored.normalizeMode as NormalizeMode) : "auto",
      originLanguage: ORIGIN_LANGUAGE_OPTIONS.some((item) => item.value === stored.originLanguage)
        ? (stored.originLanguage as OriginLanguage)
        : "auto",
      translateAnswer: stored.translateAnswer !== false,
      thinkMode: stored.thinkMode === true,
      normalizeTimeout: clampNumber(stored.normalizeTimeout, 5, 120, DEFAULT_SETTINGS.normalizeTimeout),
      chunkCharLimit: clampNumber(stored.chunkCharLimit, 200, 16000, DEFAULT_SETTINGS.chunkCharLimit),
      normalizePrompt: String(stored.normalizePrompt ?? DEFAULT_SETTINGS.normalizePrompt),
      answerTranslatePrompt: String(stored.answerTranslatePrompt ?? DEFAULT_SETTINGS.answerTranslatePrompt),
    });
  }, []);

  useEffect(() => {
    if (!saveNote) return undefined;
    const timer = window.setTimeout(() => setSaveNote(null), 2600);
    return () => window.clearTimeout(timer);
  }, [saveNote]);

  const modelSummary = useMemo(() => {
    if (routingLoading) return "Loading current routing...";
    return `${defaultProvider.toUpperCase()} / ${defaultGlobalModel || "Not set"}`;
  }, [routingLoading, defaultProvider, defaultGlobalModel]);

  const save = () => {
    const current = readStored() ?? {};
    writeStored({ ...current, ...settings });
    setSaveNote("Chat settings saved.");
  };

  const restoreDefaults = () => {
    setSettings(DEFAULT_SETTINGS);
    const current = readStored() ?? {};
    writeStored({ ...current, ...DEFAULT_SETTINGS });
    setSaveNote("Defaults restored.");
  };

  return (
    <div className="relative min-h-full overflow-hidden bg-surface-0 text-zinc-100 animate-fade-in">
      <div className="pointer-events-none absolute inset-0 bg-[radial-gradient(circle_at_8%_8%,rgba(14,165,233,0.17),transparent_30%),radial-gradient(circle_at_90%_6%,rgba(34,197,94,0.12),transparent_24%)]" />
      <div className="relative mx-auto w-full max-w-[1100px] space-y-5 px-3 py-4 sm:px-5 sm:py-5 lg:px-6">
        <header className="rounded-[24px] border border-border bg-surface-1 p-5 shadow-card-hover sm:p-6">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div>
              <p className="text-[10px] font-semibold uppercase tracking-[0.22em] text-cyan-300">Prompt Workspace</p>
              <h1 className="mt-1 text-[1.8rem] font-semibold tracking-tight text-zinc-50">Chat Settings</h1>
              <p className="mt-2 max-w-3xl text-[13px] leading-relaxed text-zinc-400">
                Configure defaults for prompt preparation, answer translation, and advanced templates used by the manual chat workspace.
              </p>
            </div>
            <Link
              to="/chat"
              className="rounded-2xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] font-semibold text-zinc-200 transition-colors hover:bg-surface-3"
            >
              Open Chat
            </Link>
          </div>
        </header>

        <section className="rounded-[24px] border border-border bg-surface-1 p-5 shadow-card-hover sm:p-6">
          <div className="grid gap-5 lg:grid-cols-[minmax(0,1.1fr)_minmax(280px,0.9fr)]">
            <div className="space-y-4">
              <div className="space-y-3 rounded-2xl border border-border bg-surface-2 px-4 py-4">
                <div className="flex items-start justify-between gap-4">
                  <div>
                    <p className="text-[13px] font-medium text-zinc-100">Normalize prompts</p>
                    <p className="mt-1 text-[11px] text-zinc-500">Translate or compress prompts before copy.</p>
                  </div>
                  <select
                    value={settings.normalizeMode}
                    onChange={(event) => setSettings((current) => ({ ...current, normalizeMode: event.target.value as NormalizeMode }))}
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
                    <p className="mt-1 text-[11px] text-zinc-500">Use this for back-translation mode.</p>
                  </div>
                  <select
                    value={settings.originLanguage}
                    onChange={(event) => setSettings((current) => ({ ...current, originLanguage: event.target.value as OriginLanguage }))}
                    className="rounded-xl border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-100 outline-none focus:border-accent/45"
                  >
                    {ORIGIN_LANGUAGE_OPTIONS.map((option) => (
                      <option key={option.value} value={option.value}>{option.label}</option>
                    ))}
                  </select>
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <p className="text-[13px] font-medium text-zinc-100">Translate agent answers</p>
                    <p className="mt-1 text-[11px] text-zinc-500">Enable when answers come back in English.</p>
                  </div>
                  <Toggle checked={settings.translateAnswer} onChange={(value) => setSettings((current) => ({ ...current, translateAnswer: value }))} />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <p className="text-[13px] font-medium text-zinc-100">Thinking mode</p>
                    <p className="mt-1 text-[11px] text-zinc-500">Only for models that expect think tags.</p>
                  </div>
                  <Toggle checked={settings.thinkMode} onChange={(value) => setSettings((current) => ({ ...current, thinkMode: value }))} />
                </div>
              </div>

              <div className="grid gap-3 sm:grid-cols-2">
                <label className="space-y-2">
                  <span className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Normalize timeout</span>
                  <input
                    type="number"
                    min={5}
                    max={120}
                    value={settings.normalizeTimeout}
                    onChange={(event) =>
                      setSettings((current) => ({
                        ...current,
                        normalizeTimeout: clampNumber(event.target.value, 5, 120, current.normalizeTimeout),
                      }))
                    }
                    className="w-full rounded-2xl border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-100 outline-none focus:border-accent/45"
                  />
                </label>

                <label className="space-y-2">
                  <span className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Chunk size</span>
                  <input
                    type="number"
                    min={200}
                    max={16000}
                    value={settings.chunkCharLimit}
                    onChange={(event) =>
                      setSettings((current) => ({
                        ...current,
                        chunkCharLimit: clampNumber(event.target.value, 200, 16000, current.chunkCharLimit),
                      }))
                    }
                    className="w-full rounded-2xl border border-border bg-surface-3 px-3 py-2 text-[12px] text-zinc-100 outline-none focus:border-accent/45"
                  />
                </label>
              </div>

              <label className="space-y-2 block">
                <span className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">System prompt for prompt compression</span>
                <textarea
                  value={settings.normalizePrompt}
                  onChange={(event) => setSettings((current) => ({ ...current, normalizePrompt: event.target.value }))}
                  rows={4}
                  className="w-full rounded-2xl border border-border bg-surface-3 px-4 py-3 text-[12px] leading-relaxed text-zinc-100 outline-none focus:border-accent/45"
                />
              </label>

              <label className="space-y-2 block">
                <span className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">System prompt for answer translation</span>
                <textarea
                  value={settings.answerTranslatePrompt}
                  onChange={(event) => setSettings((current) => ({ ...current, answerTranslatePrompt: event.target.value }))}
                  rows={4}
                  className="w-full rounded-2xl border border-border bg-surface-3 px-4 py-3 text-[12px] leading-relaxed text-zinc-100 outline-none focus:border-accent/45"
                />
              </label>

              <div className="flex flex-wrap gap-2 pt-1">
                <button
                  type="button"
                  onClick={save}
                  className="w-full rounded-2xl bg-accent px-4 py-2.5 text-[13px] font-semibold text-white shadow-glow transition-colors hover:bg-accent-hover sm:w-auto"
                >
                  Save Chat Settings
                </button>
                <button
                  type="button"
                  onClick={restoreDefaults}
                  className="w-full rounded-2xl border border-border bg-surface-2 px-4 py-2.5 text-[13px] font-semibold text-zinc-300 transition-colors hover:bg-surface-3 sm:w-auto"
                >
                  Restore Defaults
                </button>
                {saveNote && (
                  <span className="inline-flex items-center rounded-xl border border-emerald-500/25 bg-emerald-500/10 px-3 py-2 text-[12px] text-emerald-200">
                    {saveNote}
                  </span>
                )}
              </div>
            </div>

            <aside className="space-y-3 rounded-3xl border border-border bg-surface-2 px-4 py-4 shadow-inner">
              <div>
                <p className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Current model routing</p>
                <p className="mt-1 text-[12px] leading-relaxed text-zinc-300">{modelSummary}</p>
              </div>
              <div>
                <p className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Backend endpoint</p>
                <p className="mt-1 text-[12px] leading-relaxed text-zinc-300">http://127.0.0.1:47474</p>
              </div>
              <div>
                <p className="text-[10px] font-semibold uppercase tracking-[0.22em] text-zinc-500">Applies to</p>
                <p className="mt-1 text-[12px] leading-relaxed text-zinc-300">
                  Prompt Workspace chat page and persisted local chat defaults in this browser profile.
                </p>
              </div>
            </aside>
          </div>
        </section>
      </div>
    </div>
  );
}
