import {
  googleModes,
  live,
  type Headers,
  type Obj,
  type Observation,
  type Target,
} from "../contract";
import {
  type Generation,
  type Interface,
  nativeGeneration,
  route,
  variants,
} from "../examples";

export const geminiAPI: Interface = { family: "gemini" };
export const basicGemini = "gemini-2.5-flash-lite";
export const googleUsage = {
  promptTokenCount: 29,
  candidatesTokenCount: 9,
  totalTokenCount: 38,
};

export function geminiInput(
  parts: string | Obj[],
  extra: Obj = {},
  model = basicGemini,
) {
  return {
    model,
    contents: [
      {
        role: "user",
        parts: typeof parts === "string" ? [{ text: parts }] : parts,
      },
    ],
    ...extra,
  };
}

export interface GeminiOptions {
  id?: unknown;
  model?: unknown;
  finish?: string | null;
  usage?: Obj | null;
  common?: Obj;
  candidate?: Obj;
  last?: Obj;
  complete?: Obj;
  headers?: Headers;
  replyHeaders?: Headers;
  fragment?: boolean;
}

export function gemini(
  body: Obj,
  parts: Obj[],
  chunks: Obj[][],
  gate: Observation,
  options: GeminiOptions = {},
): Generation {
  const {
    id = "geminiWire4D8",
    model = body.model,
    finish = "STOP",
    usage = googleUsage,
  } = options;
  const base = { modelVersion: model, responseId: id, ...options.common };
  const final = {
    ...(finish ? { finishReason: finish } : {}),
    ...options.candidate,
  };
  const value = (parts: Obj[]) => ({
    content: { parts, role: "model" },
    index: 0,
  });
  const counts = usage ? { usageMetadata: usage } : {};
  const result = {
    ...base,
    candidates: [{ ...value(parts), ...final }],
    ...counts,
    ...options.complete,
  };
  const events = chunks.map((chunk, i) => {
    if (i < chunks.length - 1) return { ...base, candidates: [value(chunk)] };
    return {
      ...base,
      candidates: [{ ...value(chunk), ...final }],
      ...counts,
      ...options.last,
    };
  });
  return {
    body,
    result,
    events,
    gate,
    headers: options.headers,
    replyHeaders: options.replyHeaders,
    fragment: options.fragment,
  };
}

export function generate(
  body: Obj,
  pieces = ["北岸", " · 09:35"],
  options?: GeminiOptions,
) {
  return gemini(
    body,
    [{ text: pieces.join("") }],
    pieces.map((text) => [{ text }]),
    live(pieces[0], pieces[1]),
    options,
  );
}

export function geminiCases(
  id: string,
  covers: string,
  wire: Generation,
  api = geminiAPI,
  note?: string,
  target?: Target,
) {
  return variants(
    id,
    covers,
    googleModes,
    target ?? route("gemini", String(wire.body.model)),
    (mode) => nativeGeneration(mode, api, wire),
    note,
  );
}
