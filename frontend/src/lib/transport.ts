import * as features from "@/features";
import { openShellStream } from "./shell";

/** Opens an answer that does not end. A native window cannot stream one through `fetch`. */
export function openStream(
  path: string,
  signal: AbortSignal,
): Promise<Response> {
  if (features.shell) return openShellStream(path, signal);
  return fetch(path, {
    credentials: "include",
    cache: "no-store",
    headers: {
      Accept: "text/event-stream",
      "Cache-Control": "no-transform",
    },
    signal,
  });
}
