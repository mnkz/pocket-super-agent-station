import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type ShareBasis = "5h" | "week" | "day";

/** Part de quota (calculée en Rust) d'une dépense. */
export interface Share {
  percent: number;
  basis: ShareBasis;
  capacityUsd: number;
  /** Vrai si la capacité est une estimation (quota de référence ou budget du jour), pas un quota mesuré. */
  estimated: boolean;
  /** Date (ms) du dernier quota réel qui a calibré la référence, sinon null. */
  calibratedAt: number | null;
}

export interface ShareQuery {
  key: string;
  cliId: string | null;
  projectId: number | null;
  usd: number;
}

export interface CliShare {
  cliId: string;
  usd: number;
  share: Share | null;
}

export interface TodayShare {
  totalUsd: number;
  headline: Share | null;
  headlineCli: string | null;
  perCli: CliShare[];
}

/** Recharge à chaque changement de la requête et à chaque événement `usage-changed`. */
function useRemote<T>(args: string, load: () => Promise<T>): T | undefined {
  const [data, setData] = useState<T | undefined>(undefined);
  const [tick, setTick] = useState<number>(0);
  useEffect(() => {
    let cancelled = false;
    let un: (() => void) | undefined;
    void listen("usage-changed", () => setTick((n) => n + 1)).then((f) => {
      if (cancelled) f();
      else un = f;
    });
    return () => {
      cancelled = true;
      un?.();
    };
  }, []);
  useEffect(() => {
    let cancelled = false;
    load()
      .then((d) => {
        if (!cancelled) setData(d);
      })
      .catch(() => {
        if (!cancelled) setData(undefined);
      });
    return () => {
      cancelled = true;
    };
    // `load` est recréée à chaque rendu ; `args` en porte le contenu.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [args, tick]);
  return data;
}

/** Parts de quota de plusieurs dépenses d'un coup ; `null` = rien à afficher en %. */
export function useShares(queries: ShareQuery[]): Map<string, Share | null> {
  const args = JSON.stringify(queries);
  const res = useRemote<{ key: string; share: Share | null }[]>(args, () =>
    queries.length === 0 ? Promise.resolve([]) : invoke("usage_shares", { queries }),
  );
  return useMemo(() => new Map((res ?? []).map((r) => [r.key, r.share])), [res]);
}

/** Part du jour : % par CLI et, en tête, la plus consommée. */
export function useTodayShare(projectId: number | null, stationOnly: boolean = false): TodayShare | undefined {
  return useRemote<TodayShare>(`today|${projectId ?? ""}|${stationOnly}`, () =>
    invoke("usage_share_today", { projectId, stationOnly }),
  );
}
