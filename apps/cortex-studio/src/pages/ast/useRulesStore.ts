import { create } from "zustand";

const API = "http://127.0.0.1:47474";

interface RulesStoreState {
  globalInstructions: string;
  globalInstructionsJson: string;
  globalInstructionsDual: boolean;
  globalInstructionsEnabled: boolean;
  isLoading: boolean;
  isSaving: boolean;
  saveMessage: string | null;
  lastSavedAt: string | null;
  hasUnsavedChanges: boolean;
  loadRules: () => Promise<void>;
  setGlobalInstructions: (value: string) => void;
  setGlobalInstructionsJson: (value: string) => void;
  setGlobalInstructionsDual: (value: boolean) => void;
  setGlobalInstructionsEnabled: (value: boolean) => void;
  appendSnippet: (value: string) => void;
  saveRules: () => Promise<void>;
  resetRules: () => void;
}

const DEFAULT_RULES = [
  "Always write tests for new behavior.",
  "Never use Python when a shell command or native tool is sufficient.",
  "Prefer focused patches over broad rewrites.",
].join("\n");

interface GlobalRulesResponse {
  super_global_enabled: boolean;
  super_global_content: string;
  super_global_json: string;
  super_global_dual: boolean;
}

export const useRulesStore = create<RulesStoreState>((set, get) => ({
  globalInstructions: DEFAULT_RULES,
  globalInstructionsJson: "",
  globalInstructionsDual: false,
  globalInstructionsEnabled: true,
  isLoading: false,
  isSaving: false,
  saveMessage: null,
  lastSavedAt: null,
  hasUnsavedChanges: false,

  loadRules: async () => {
    set({ isLoading: true, saveMessage: null });

    try {
      const response = await fetch(`${API}/api/rules/global`);
      if (!response.ok) {
        throw new Error(await response.text().catch(() => response.statusText));
      }

      const payload = (await response.json()) as GlobalRulesResponse;
      set({
        globalInstructions: payload.super_global_content ?? DEFAULT_RULES,
        globalInstructionsJson: payload.super_global_json ?? "",
        globalInstructionsDual: payload.super_global_dual ?? false,
        globalInstructionsEnabled: payload.super_global_enabled ?? true,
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

  setGlobalInstructions: (value) => set({ globalInstructions: value, hasUnsavedChanges: true, saveMessage: null }),
  setGlobalInstructionsJson: (value) => set({ globalInstructionsJson: value, hasUnsavedChanges: true, saveMessage: null }),
  setGlobalInstructionsDual: (value) => set({ globalInstructionsDual: value, hasUnsavedChanges: true, saveMessage: null }),
  setGlobalInstructionsEnabled: (value) => set({ globalInstructionsEnabled: value, hasUnsavedChanges: true, saveMessage: null }),

  appendSnippet: (value) =>
    set((state) => ({
      globalInstructions: state.globalInstructions.trim()
        ? `${state.globalInstructions.trim()}\n${value}`
        : value,
      hasUnsavedChanges: true,
      saveMessage: null,
    })),

  saveRules: async () => {
    set({ isSaving: true, saveMessage: null });

    try {
      const state = get();
      const response = await fetch(`${API}/api/rules/global`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          super_global_enabled: state.globalInstructionsEnabled,
          super_global_content: state.globalInstructions,
          super_global_json: state.globalInstructionsJson,
          super_global_dual: state.globalInstructionsDual,
        }),
      });

      if (!response.ok) {
        throw new Error(await response.text().catch(() => response.statusText));
      }

      set({
        isSaving: false,
        hasUnsavedChanges: false,
        saveMessage: "Rules saved to backend.",
        lastSavedAt: new Date().toISOString(),
      });
    } catch (error) {
      set({
        isSaving: false,
        saveMessage: error instanceof Error ? error.message : String(error),
      });
    }
  },

  resetRules: () => {
    set({
      globalInstructions: DEFAULT_RULES,
      globalInstructionsJson: "",
      globalInstructionsDual: false,
      globalInstructionsEnabled: true,
      isSaving: false,
      hasUnsavedChanges: true,
      saveMessage: "Defaults restored locally. Save to persist them.",
    });
  },
}));