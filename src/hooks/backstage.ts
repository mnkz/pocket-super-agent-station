import { invoke } from "@tauri-apps/api/core";

export interface BackstageSetting {
  id: "context" | "skillsKept" | "routing" | "effort" | "ponytail" | "compact" | "web" | "mcp" | "stationMcp";
  active: boolean;
  detail: string | null;
}

export interface BackstageSkill {
  name: string;
  description: string;
  source: "global" | "project";
  viaLibrary: boolean;
  preferred: boolean;
}

export interface Backstage {
  agentId: number;
  agentName: string;
  launched: boolean;
  profileName: string | null;
  cliId: string | null;
  cliName: string | null;
  cliVersion: string | null;
  program: string | null;
  model: string | null;
  modelReason: "chosen" | "tier" | "cliDefault";
  tier: "light" | "standard" | "heavy" | null;
  effort: string | null;
  settings: BackstageSetting[];
  skillsVisible: boolean;
  skills: BackstageSkill[];
  secrets: string[];
  worktree: string;
  branch: string;
  baseBranch: string;
  isolation: boolean;
  ports: number[];
  permissionMode: string;
  autonomy: string;
  costUsd: number | null;
  quotaPercent: number | null;
  quotaLabel: string | null;
  packCostPct: number;
  packOk: number;
  packTotal: number;
  packDate: string;
  args: string[];
}

export const agentBackstage = (agentId: number): Promise<Backstage> =>
  invoke<Backstage>("agent_backstage", { agentId });
