import { useEffect, useState } from "react";
import { mutate } from "swr";

export function refreshAnnouncements() {
  return mutate((key) => Array.isArray(key) && key[0] === "announcements");
}

export async function withServerTime<T extends { now_ms: number }>(response: Promise<T>) {
  return { ...(await response), received_ms: Date.now() };
}

// Anchor timers to the API clock. A user's local clock may be minutes ahead or behind.
export function useAnnouncementTime(
  sample: { now_ms: number; received_ms: number } | undefined,
  boundaries: (number | null | undefined)[],
  onBoundary?: () => void,
) {
  const [tick, setTick] = useState(() => Date.now());
  const server = sample?.now_ms ?? 0;
  const received = sample?.received_ms ?? 0;
  const now = server + Math.max(0, tick - received);
  let next = Infinity;
  for (const time of boundaries) {
    if (time != null && time > now) next = Math.min(time, next);
  }
  useEffect(() => {
    if (!Number.isFinite(next)) return;
    const deadline = received + next - server;
    const timer = window.setTimeout(
      () => {
        const current = Date.now();
        setTick(current);
        if (current >= deadline) onBoundary?.();
      },
      Math.min(2_147_483_647, Math.max(0, deadline - Date.now())),
    );
    return () => window.clearTimeout(timer);
  }, [received, server, next, tick, onBoundary]);
  return now;
}
