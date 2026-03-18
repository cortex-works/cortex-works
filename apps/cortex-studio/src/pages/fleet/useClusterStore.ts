import { useEffect, useState } from "react";

export interface ClusterTelemetryPoint {
  capturedAt: number;
  aggregateCpuUsagePercent: number | null;
  aggregateVramPressure: number | null;
  serviceHealthScore: number;
  workloadReadyCount: number;
  activeNodeCount: number;
}

interface ClusterStoreShape {
  history: ClusterTelemetryPoint[];
}

const STORAGE_KEY = "cortex-fleet-cluster-history-v1";
const MAX_POINTS = 20;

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

export function useClusterStore(snapshot: ClusterTelemetryPoint | null) {
  const [history, setHistory] = useState<ClusterTelemetryPoint[]>(() => loadHistory());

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
      try {
        window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ history: next }));
      } catch {
        // Ignore storage failures; the page can still operate with in-memory state.
      }
      return next;
    });
  }, [snapshot]);

  return { history };
}