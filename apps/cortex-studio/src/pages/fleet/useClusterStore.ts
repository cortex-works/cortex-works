import { useEffect, useState, useCallback } from "react";

// ─────────────────────────────────────────────────────────────────────────────
// Constants
// ─────────────────────────────────────────────────────────────────────────────

const API_BASE = "http://127.0.0.1:47474";
const STORAGE_KEY = "cortex-fleet-cluster-history-v1";
const MAX_POINTS = 20;

// ─────────────────────────────────────────────────────────────────────────────
// Types
// ─────────────────────────────────────────────────────────────────────────────

export interface ClusterTelemetryPoint {
  capturedAt: number;
  aggregateCpuUsagePercent: number | null;
  aggregateVramPressure: number | null;
  serviceHealthScore: number;
  workloadReadyCount: number;
  activeNodeCount: number;
}

export interface FleetProfile {
  id: number;
  node_name: string;
  ip_address: string;
  os_type: "windows" | "linux" | "macos";
  username: string;
  auth_method: "password" | "ssh_key";
  auth_secret: string;
  default_workspace_path: string;
  env_vars?: Record<string, string> | null;
  remote_binary_path?: string | null;
  is_online: boolean;
}

export interface FleetProfileCreate {
  node_name: string;
  ip_address: string;
  os_type: "windows" | "linux" | "macos";
  username: string;
  auth_method: "password" | "ssh_key";
  auth_secret: string;
  default_workspace_path: string;
  env_vars?: Record<string, string>;
}

interface ClusterStoreShape {
  history: ClusterTelemetryPoint[];
}

interface ClusterStore {
  // Telemetry
  history: ClusterTelemetryPoint[];

  // Fleet Profiles
  profiles: FleetProfile[];
  profilesLoading: boolean;
  profilesError: string | null;

  // Helpers
  fetchProfiles: () => Promise<void>;
  createProfile: (payload: FleetProfileCreate) => Promise<void>;
  updateProfile: (id: number, payload: Partial<FleetProfileCreate>) => Promise<void>;
  deleteProfile: (id: number) => Promise<void>;
  clearProfilesError: () => void;
}

// ─────────────────────────────────────────────────────────────────────────────
// Telemetry History (localStorage)
// ─────────────────────────────────────────────────────────────────────────────

function loadHistory(): ClusterTelemetryPoint[] {
  if (typeof window === "undefined") {
    return [];
  }

  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      return [];
    }

    const parsed = JSON.parse(raw) as ClusterStoreShape;
    if (!parsed || !Array.isArray(parsed.history)) {
      return [];
    }

    return parsed.history.filter((entry) => typeof entry?.capturedAt === "number");
  } catch {
    return [];
  }
}

function saveHistory(history: ClusterTelemetryPoint[]): void {
  if (typeof window === "undefined") {
    return;
  }

  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ history }));
  } catch {
    // Ignore storage failures.
  }
}

// ─────────────────────────────────────────────────────────────────────────────
// Hook
// ─────────────────────────────────────────────────────────────────────────────

export function useClusterStore(snapshot: ClusterTelemetryPoint | null): ClusterStore {
  const [history, setHistory] = useState<ClusterTelemetryPoint[]>(() => loadHistory());
  const [profiles, setProfiles] = useState<FleetProfile[]>([]);
  const [profilesLoading, setProfilesLoading] = useState(false);
  const [profilesError, setProfilesError] = useState<string | null>(null);

  // Update telemetry history when new snapshot arrives
  useEffect(() => {
    if (!snapshot) {
      return;
    }

    setHistory((current) => {
      const last = current[current.length - 1];
      if (last && last.capturedAt === snapshot.capturedAt) {
        return current;
      }

      const next = [...current, snapshot].slice(-MAX_POINTS);
      saveHistory(next);
      return next;
    });
  }, [snapshot]);

  // Fetch fleet profiles with proper error handling
  const fetchProfiles = useCallback(async () => {
    setProfilesLoading(true);
    setProfilesError(null);
    try {
      const res = await fetch(`${API_BASE}/api/fleet/profiles`);
      if (!res.ok) {
        const text = await res.text().catch(() => res.statusText);
        throw new Error(`Server error: ${text}`);
      }
      const data = (await res.json()) as FleetProfile[];
      setProfiles(data);
      setProfilesError(null);
    } catch (err) {
      const message = err instanceof Error ? err.message : "Failed to reach backend daemon.";
      setProfilesError(message);
      setProfiles([]);
    } finally {
      setProfilesLoading(false);
    }
  }, []);

  // Create a new profile
  const createProfile = useCallback(async (payload: FleetProfileCreate) => {
    const res = await fetch(`${API_BASE}/api/fleet/profiles`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    if (!res.ok) {
      let message = res.statusText;
      try {
        const body = await res.json();
        message = body?.error ?? body?.message ?? JSON.stringify(body);
      } catch {
        message = await res.text().catch(() => res.statusText);
      }
      throw new Error(message);
    }
    await fetchProfiles();
  }, [fetchProfiles]);

  // Update an existing profile
  const updateProfile = useCallback(async (id: number, payload: Partial<FleetProfileCreate>) => {
    const res = await fetch(`${API_BASE}/api/fleet/profiles/${id}`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    if (!res.ok) {
      const text = await res.text().catch(() => res.statusText);
      throw new Error(`Failed to update profile: ${text}`);
    }
    await fetchProfiles();
  }, [fetchProfiles]);

  // Delete a profile (with confirmation)
  const deleteProfile = useCallback(async (id: number) => {
    const confirmed = window.confirm("Delete this machine profile from Fleet Vault?");
    if (!confirmed) return;

    const res = await fetch(`${API_BASE}/api/fleet/profiles/${id}`, { method: "DELETE" });
    if (!res.ok) {
      const text = await res.text().catch(() => res.statusText);
      throw new Error(`Failed to delete profile: ${text}`);
    }
    await fetchProfiles();
  }, [fetchProfiles]);

  // Clear error state
  const clearProfilesError = useCallback(() => {
    setProfilesError(null);
  }, []);

  return {
    history,
    profiles,
    profilesLoading,
    profilesError,
    fetchProfiles,
    createProfile,
    updateProfile,
    deleteProfile,
    clearProfilesError,
  };
}