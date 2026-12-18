import {
  both,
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

export const chatAPI: Interface = { family: "chat" };
export const basicChat = "gpt-4.1";
export const chatUsage = {
  prompt_tokens: 29,
  completion_tokens: 9,
  total_tokens: 38,
  prompt_tokens_details: { cached_tokens: 0 },
  completion_tokens_details: { reasoning_tokens: 0 },
};

export function chatInput(
  content: unknown,
  extra: Obj = {},
  model = basicChat,
) {
  return { model, messages: [{ role: "user", content }], ...extra };
}

export interface ChatOptions {
  id?: unknown;
  created?: unknown;
  model?: string;
  initial?: Obj | null;
  finish?: string;
  gate?: Observation;
  message?: Obj;
  deltas?: Obj[];
  finalDelta?: Obj;
  usage?: Obj | null;
  include?: boolean;
  streamOptions?: Obj;
  common?: Obj;
  complete?: Obj;
  headers?: Headers;
  replyHeaders?: Headers;
  fragment?: boolean;
}

export function choice(
  delta: Obj,
  finish_reason: string | null = null,
  index = 0,
  logprobs: unknown = null,
) {
  return { index, delta, logprobs, finish_reason };
}

export function chatChunk(model: string, choices: Obj[], extra: Obj = {}) {
  return {
    id: "chatcmpl_wireA8",
    object: "chat.completion.chunk",
    created: 1_798_000_120,
    model,
    choices,
    ...extra,
  };
}

/** Build only the OpenAI Chat wire shape. A supplied message or delta array replaces the text default. */
export function chat(
  body: Obj,
  pieces = ["北岸", " · 09:35"],
  options: ChatOptions = {},
): Generation {
  const {
    id = "chatcmpl_wireA8",
    created = 1_798_000_120,
    model = String(body.model),
    finish = "stop",
    usage = chatUsage,
    include = usage !== null,
    common = {},
    initial = { role: "assistant", content: "" },
    finalDelta = {},
    message = { role: "assistant", content: pieces.join(""), refusal: null },
    deltas = pieces.map((content) => ({ content })),
    gate = live(pieces[0], pieces[1]),
  } = options;
  const meta = { id, created, model, ...common };
  const result = {
    ...meta,
    object: "chat.completion",
    choices: [{ index: 0, message, logprobs: null, finish_reason: finish }],
    ...(usage ? { usage } : {}),
    ...options.complete,
  };
  const partial = (delta: Obj, reason: string | null = null) =>
    chatChunk(model, [choice(delta, reason)], {
      ...meta,
      ...(include ? { usage: null } : {}),
    });
  const events: Obj[] = [];
  if (initial) events.push(partial(initial));
  for (const delta of deltas) events.push(partial(delta));
  events.push(partial(finalDelta, finish));
  if (include) events.push(chatChunk(model, [], { ...meta, usage }));
  return {
    body,
    result,
    events,
    gate,
    streamOptions:
      options.streamOptions ?? (include ? { include_usage: true } : undefined),
    headers: options.headers,
    replyHeaders: options.replyHeaders,
    fragment: options.fragment,
  };
}

export function functionCall(id: string, name: string, args: string) {
  return { id, type: "function", function: { name, arguments: args } };
}

export function callDelta(
  index: number,
  args: string,
  start?: { id: string; name: string },
) {
  return {
    index,
    ...(start ? { id: start.id, type: "function" } : {}),
    function: { ...(start ? { name: start.name } : {}), arguments: args },
  };
}

export function chatCases(
  id: string,
  covers: string,
  wire: Generation,
  target: Partial<Target> = {},
  api: Interface = chatAPI,
  note?: string,
) {
  return variants(
    id,
    covers,
    both,
    route("chat_completion", String(wire.body.model), {
      dialect: "openai",
      ...target,
    }),
    (mode) => nativeGeneration(mode, api, wire),
    note,
  );
}
