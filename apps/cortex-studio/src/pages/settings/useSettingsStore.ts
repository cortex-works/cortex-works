import { create } from "zustand";

const API = "http://127.0.0.1:47474";

export interface ModelOption {
  id: string;
  label: string;
  provider: "anthropic" | "openai" | "ollama";
}

interface SettingsStoreState {
  anthropicApiKey: string;
  openaiApiKey: string;
  ollamaBaseUrl: string;
  defaultGlobalModel: string;
  defaultProvider: "anthropic" | "openai" | "ollama";
  isLoading: boolean;
  isSaving: boolean;
  saveMessage: string | null;
  lastSavedAt: string | null;
  hasUnsavedChanges: boolean;
  loadSettings: () => Promise<void>;
  setAnthropicApiKey: (value: string) => void;
  setOpenaiApiKey: (value: string) => void;
  setOllamaBaseUrl: (value: string) => void;
  setDefaultGlobalModel: (value: string) => void;
  saveSettings: () => Promise<void>;
  resetSettings: () => void;
}

export const GLOBAL_MODEL_OPTIONS: ModelOption[] = [
  { id: "claude-sonnet-4-5", label: "Claude Sonnet 4.5", provider: "anthropic" },
  { id: "claude-opus-4-1", label: "Claude Opus 4.1", provider: "anthropic" },
  { id: "gpt-5.4", label: "GPT-5.4", provider: "openai" },
  { id: "gpt-5.4-mini", label: "GPT-5.4 Mini", provider: "openai" },
  { id: "llama3.2:latest", label: "Llama 3.2", provider: "ollama" },
  { id: "qwen2.5-coder:latest", label: "Qwen 2.5 Coder", provider: "ollama" },
];

const defaults = {
  anthropicApiKey: "",
  openaiApiKey: "",
  ollamaBaseUrl: "http://127.0.0.1:11434",
  defaultGlobalModel: "gpt-5.4",
  defaultProvider: "openai" as const,
};

interface GlobalSettingsResponse {
  anthropic_api_key: string;
  openai_api_key: string;
  ollama_base_url: string;
  default_global_model: string;
  default_provider: "anthropic" | "openai" | "ollama";
}

function inferProviderFromModel(modelId: string): "anthropic" | "openai" | "ollama" {
  return GLOBAL_MODEL_OPTIONS.find((option) => option.id === modelId)?.provider ?? "openai";
}

export const useSettingsStore = create<SettingsStoreState>((set, get) => ({
  ...defaults,
  isLoading: false,
  isSaving: false,
  saveMessage: null,
  lastSavedAt: null,
  hasUnsavedChanges: false,

  loadSettings: async () => {
    set({ isLoading: true, saveMessage: null });

    try {
      const response = await fetch(`${API}/api/settings/global-llm`);
      if (!response.ok) {
        throw new Error(await response.text().catch(() => response.statusText));
      }

      const payload = (await response.json()) as GlobalSettingsResponse;
      set({
        anthropicApiKey: payload.anthropic_api_key ?? defaults.anthropicApiKey,
        openaiApiKey: payload.openai_api_key ?? defaults.openaiApiKey,
        ollamaBaseUrl: payload.ollama_base_url ?? defaults.ollamaBaseUrl,
        defaultGlobalModel: payload.default_global_model ?? defaults.defaultGlobalModel,
        defaultProvider: payload.default_provider ?? inferProviderFromModel(payload.default_global_model ?? defaults.defaultGlobalModel),
        isLoading: false,
        hasUnsavedChanges: false,
      });
    } catch (error) {
      set({
        isLoading: false,
        saveMessage: error instanceof Error ? error.message : String(error),
      });
    }
  },

  setAnthropicApiKey: (value) => set({ anthropicApiKey: value, hasUnsavedChanges: true, saveMessage: null }),
  setOpenaiApiKey: (value) => set({ openaiApiKey: value, hasUnsavedChanges: true, saveMessage: null }),
  setOllamaBaseUrl: (value) => set({ ollamaBaseUrl: value, hasUnsavedChanges: true, saveMessage: null }),
  setDefaultGlobalModel: (value) => set({ defaultGlobalModel: value, defaultProvider: inferProviderFromModel(value), hasUnsavedChanges: true, saveMessage: null }),

  saveSettings: async () => {
    set({ isSaving: true, saveMessage: null });
    const state = get();

    try {
      const response = await fetch(`${API}/api/settings/global-llm`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          anthropic_api_key: state.anthropicApiKey,
          openai_api_key: state.openaiApiKey,
          ollama_base_url: state.ollamaBaseUrl,
          default_global_model: state.defaultGlobalModel,
          default_provider: state.defaultProvider,
        }),
      });

      if (!response.ok) {
        throw new Error(await response.text().catch(() => response.statusText));
      }

      set({
        isSaving: false,
        hasUnsavedChanges: false,
        saveMessage: "Saved to backend settings.",
        lastSavedAt: new Date().toISOString(),
      });
    } catch (error) {
      set({
        isSaving: false,
        saveMessage: error instanceof Error ? error.message : String(error),
      });
    }
  },

  resetSettings: () => {
    set({
      ...defaults,
      hasUnsavedChanges: true,
      saveMessage: "Defaults restored locally. Save to persist them.",
    });
  },
}));