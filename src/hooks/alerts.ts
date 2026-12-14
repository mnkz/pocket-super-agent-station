import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createResource } from "./resource";

export type AlertKind = "sessionEnd" | "waiting" | "drift" | "quota" | "ask" | "budget" | "pace" | "conflict" | "night" | "trust" | "permission";

export interface Alert {
  id: number;
  /** Millisecondes depuis l'epoch. */
  ts: number;
  kind: AlertKind;
  agentId: number | null;
  agent: string;
  message: string;
  failed: boolean;
  /** Lue : ne compte plus dans la cloche (état côté Rust). */
  read: boolean;
}

/** Historique des alertes (plus récente d'abord), rechargé à chaque `alerts-changed`. */
export const alertsRes = createResource<"all", Alert[]>(() => invoke<Alert[]>("list_alerts"));

let listening = false;
/** `onAlert` est appelé pour chaque alerte reçue pendant que la fenêtre a le focus. */
export function listenAlerts(onAlert: (a: Alert) => void): void {
  if (listening) return;
  listening = true;
  void listen("alerts-changed", () => {
    void alertsRes.reload("all");
  });
  void listen<Alert>("alert", (e) => onAlert(e.payload));
}

/** Marque des alertes comme lues (toutes si `ids` est absent) ; Rust recharge la cloche. */
export function markAlertsRead(ids?: readonly number[]): Promise<void> {
  return invoke<void>("mark_alerts_read", { ids: ids ?? null });
}
