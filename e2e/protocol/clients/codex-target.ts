import type { Headers, Mode, Target } from "../contract";
import { type Interface, responsesTarget } from "../examples";

export const codexBase = "/backend-api/codex";
export const codexPath = codexBase + "/responses";
export const codexBeta = "responses_websockets=2026-02-06";
export const codexWS = { "openai-beta": codexBeta };
export const codexModes = ["sse", "ws"] as const;
export type CodexMode = (typeof codexModes)[number];

export function codexAPI(
  mode: CodexMode,
  headers: Headers = {},
  direct = false,
): Interface {
  return {
    family: "responses",
    path: direct ? codexPath : "/v1/responses",
    upstreamPath: codexPath,
    dataOnly: true,
    headers: { ...headers, ...(mode === "ws" ? codexWS : {}) },
  };
}

export function codexTarget(
  model: string,
  input: Mode,
  output: CodexMode,
  auto = false,
): Target {
  const transport =
    output === "ws" ? (input === "ws" ? "follow" : "prefer_ws") : "http";
  return {
    ...responsesTarget(model, output, {
      dialect: "codex",
      transport,
      ...(output === "ws" ? { continuation: true, auto_prefix: auto } : {}),
    }),
    base: codexBase,
  };
}
