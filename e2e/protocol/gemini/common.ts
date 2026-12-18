import { googleModes, live, type Obj, type Observation } from "../contract";
import {
  type Generation,
  type Interface,
  nativeGeneration,
  route,
  variants,
} from "../examples";
import { rejected } from "../fixtures/failure";
import {
  generate,
  gemini,
  geminiAPI,
  geminiCases,
  geminiInput,
  type GeminiOptions,
} from "../fixtures/gemini";
import { b64 } from "../fixtures/media";

export const hydrogen = "gemini-4-hydrogen";
export const carbon = "gemini-4-carbon";
export const neon = "gemini-4-neon";
export const flash = "gemini-3.8-flash";
export const six = "gemini-3.6-flash";
export const lite = "gemini-3.5-flash-lite";
export const legacy = "gemini-2.5-flash-lite";
export const streams = ["sse", "array"] as const;
export const question = "What time does the ferry leave?";
export const text = (text: string, extra: Obj = {}) => ({ text, ...extra });
export const visitor = (...parts: Obj[]) => ({ role: "user", parts });
export const assistant = (...parts: Obj[]) => ({ role: "model", parts });
export const start = visitor(text(question));
export const follow = visitor(text("When does it return?"));
export const instruction = { parts: [text("Use local time.")] };
export const signature = b64("opaque-synthetic-thought-42");
export const signed = { thoughtSignature: signature };
export const pieces = ["North pier", " at 09:35."];
export const proof = live("North", "09:35");
export const tool = {
  name: "departure",
  description: "Find a departure for a specified pier.",
  parameters: {
    type: "OBJECT",
    properties: { port: { type: "STRING" } },
    required: ["port"],
  },
};
export const functions = [{ functionDeclarations: [tool] }];
export const body = (
  extra: Obj = {},
  model = hydrogen,
  parts: Obj[] | string = question,
) => geminiInput(parts, extra, model);
export const config = (
  generationConfig: Obj,
  model = hydrogen,
  extra: Obj = {},
) => body({ generationConfig, ...extra }, model);
export const sample = (
  id: string,
  tags: string,
  wire: Generation,
  api = geminiAPI,
  note?: string,
) => geminiCases("gemini/" + id, tags, wire, api, note);
export const answer = (
  query: Obj,
  options: GeminiOptions,
  fragments = pieces,
) => {
  if (
    !Number(options.usage?.thoughtsTokenCount) ||
    (!/^gemini-[34]\./.test(String(query.model)) &&
      !/^gemini-4-/.test(String(query.model)))
  )
    return generate(query, fragments, options);
  const chunks = fragments.map((value, index) => [
    text(value, index + 1 === fragments.length ? signed : {}),
  ]);
  return gemini(
    query,
    [text(fragments.join(""), signed)],
    chunks,
    live(fragments[0], fragments[1]),
    options,
  );
};
export const simple = (
  id: string,
  tags: string,
  query: Obj,
  options: GeminiOptions = {},
  note?: string,
  api = geminiAPI,
) => sample(id, tags, answer(query, options), api, note);
export const custom = (
  id: string,
  tags: string,
  query: Obj,
  parts: Obj[],
  chunks: Obj[][],
  gate: Observation,
  ...[options = {}, note]: [options?: GeminiOptions, note?: string]
) =>
  sample(
    id,
    tags,
    gemini(query, parts, chunks, gate, options),
    geminiAPI,
    note,
  );
export const onlyStreams = (
  id: string,
  tags: string,
  wire: Generation,
  note?: string,
  api = geminiAPI,
) =>
  variants(
    "gemini/" + id,
    tags,
    streams,
    route("gemini", String(wire.body.model)),
    (mode) => nativeGeneration(mode, api, wire),
    note,
  );
export const sequence = (
  id: string,
  tags: string,
  items: Generation[],
  note?: string,
  api: Interface = geminiAPI,
) =>
  variants(
    "gemini/" + id,
    tags,
    googleModes,
    route("gemini", String(items[0].body.model)),
    (mode) => items.map((item) => nativeGeneration(mode, api, item)),
    note,
  );
export const invalid = (
  id: string,
  tags: string,
  query: Obj,
  message: string,
  api = geminiAPI,
) => rejected("gemini/" + id, tags, api, query, { message });

export function count(
  promptTokenCount: number,
  candidatesTokenCount: number,
  thoughtsTokenCount = 0,
  toolUsePromptTokenCount = 0,
  extra: Obj = {},
) {
  return {
    promptTokenCount,
    candidatesTokenCount,
    thoughtsTokenCount,
    toolUsePromptTokenCount,
    totalTokenCount:
      promptTokenCount +
      candidatesTokenCount +
      thoughtsTokenCount +
      toolUsePromptTokenCount,
    ...extra,
  };
}
