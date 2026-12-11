import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export interface McpInfo {
  active: boolean;
  /** URL du serveur MCP de la station (sans jeton). */
  url: string | null;
}

const INACTIVE: McpInfo = { active: false, url: null };

/** État du serveur MCP (lu une fois : l'URL ne change pas pendant la vie de l'app). */
export function useMcpInfo(): McpInfo {
  const [info, setInfo] = useState<McpInfo>(INACTIVE);
  useEffect(() => {
    let disposed = false;
    invoke<McpInfo>("mcp_info")
      .then((i) => {
        if (!disposed) setInfo(i);
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
    };
  }, []);
  return info;
}
