import { useEffect, useState } from "react";

/** "42s", "3m", "1h" — how long it has been in its status. */
export function elapsed(sinceMs: number, now: number): string {
  const s = Math.max(0, Math.floor((now - sinceMs) / 1000));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  return `${Math.floor(s / 3600)}h`;
}

/** "5h", "3d", "2mo" — how long ago a commit or a file's change was. */
export function ago(epochSeconds: number): string {
  const s = Math.max(0, Date.now() / 1000 - epochSeconds);
  const units: [number, string][] = [
    [60, "s"],
    [3600, "m"],
    [86400, "h"],
    [86400 * 30, "d"],
    [86400 * 365, "mo"],
  ];
  if (s < 60) return `${Math.floor(s)}s`;
  for (let i = 1; i < units.length; i++) {
    if (s < units[i][0]) {
      return `${Math.floor(s / units[i - 1][0])}${units[i][1]}`;
    }
  }
  return `${Math.floor(s / (86400 * 365))}y`;
}

/** The current time, ticking each second while `active`. */
export function useNow(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [active]);
  return now;
}
