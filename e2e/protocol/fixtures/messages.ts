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

export const currentVersion = "2026-10-21";
export const legacyVersion = "2023-06-01";
export const basicClaude = "claude-sonnet-4-6";

export function messagesAPI(
  version = legacyVersion,
  beta?: string,
  extra: Partial<Interface> = {},
): Interface {
  return {
    family: "messages",
    auth: version === legacyVersion ? "x-api-key" : "bearer",
    ...extra,
    headers: {
      "anthropic-version": version,
      ...(beta ? { "anthropic-beta": beta } : {}),
      ...extra.headers,
    },
  };
}

export function messageInput(
  content: unknown,
  extra: Obj = {},
  model = basicClaude,
) {
  return {
    model,
    max_tokens: 512,
    messages: [{ role: "user", content }],
    ...extra,
  };
}

export interface Block {
  full: Obj;
  start: Obj;
  changes: Obj[];
}

export function wholeBlock(block: Obj): Block {
  return { full: block, start: block, changes: [] };
}

export function textBlock(pieces: string[], citations?: Obj[]): Block {
  return {
    full: {
      type: "text",
      text: pieces.join(""),
      ...(citations ? { citations } : {}),
    },
    start: { type: "text", text: "", ...(citations ? { citations: [] } : {}) },
    changes: [
      ...pieces.map((text) => ({ type: "text_delta", text })),
      ...(citations ?? []).map((citation) => ({
        type: "citations_delta",
        citation,
      })),
    ],
  };
}

export function thoughtBlock(pieces: string[], signature?: string): Block {
  return {
    full: {
      type: "thinking",
      thinking: pieces.join(""),
      signature: signature ?? "",
    },
    start: { type: "thinking", thinking: "", signature: "" },
    changes: [
      ...pieces.map((thinking) => ({ type: "thinking_delta", thinking })),
      ...(signature === undefined
        ? []
        : [{ type: "signature_delta", signature }]),
    ],
  };
}

export function toolBlock(
  id: string,
  name: string,
  input: unknown,
  pieces: string[],
  extra: Obj = {},
): Block {
  const header = { type: "tool_use", id, name, ...extra };
  return {
    full: { ...header, input },
    start: { ...header, input: {} },
    changes: pieces.map((partial_json) => ({
      type: "input_json_delta",
      partial_json,
    })),
  };
}

export function blockEvents(block: Block, index: number) {
  return [
    { type: "content_block_start", index, content_block: block.start },
    ...block.changes.map((delta) => ({
      type: "content_block_delta",
      index,
      delta,
    })),
    { type: "content_block_stop", index },
  ];
}

export interface MessageOptions {
  id?: unknown;
  model?: string;
  stop?: string | null;
  stopSequence?: string | null;
  usage?: Obj;
  startUsage?: Obj;
  deltaUsage?: Obj;
  common?: Obj;
  start?: Obj;
  delta?: Obj;
  complete?: Obj;
  headers?: Headers;
  replyHeaders?: Headers;
  fragment?: boolean;
}

export const msgUsage = {
  input_tokens: 29,
  cache_creation_input_tokens: 0,
  cache_read_input_tokens: 0,
  output_tokens: 9,
};

export function messages(
  body: Obj,
  blocks: Block[],
  gate: Observation,
  options: MessageOptions = {},
): Generation {
  const {
    id = "msg_01WireProfileB71",
    model = String(body.model),
    usage = msgUsage,
    stop = "end_turn",
    stopSequence = null,
    startUsage = { ...usage, output_tokens: 1 },
    deltaUsage = { output_tokens: usage.output_tokens },
  } = options;
  const base = {
    id,
    type: "message",
    role: "assistant",
    model,
    ...options.common,
  };
  const end = { stop_reason: stop, stop_sequence: stopSequence };
  const result = {
    ...base,
    content: blocks.map((b) => b.full),
    ...end,
    usage,
    ...options.complete,
  };
  const opening = {
    ...base,
    content: [],
    stop_reason: null,
    stop_sequence: null,
    usage: startUsage,
    ...options.start,
  };
  const events = [
    { type: "message_start", message: opening },
    ...blocks.flatMap(blockEvents),
    {
      type: "message_delta",
      delta: { ...end, ...options.delta },
      usage: deltaUsage,
    },
    { type: "message_stop" },
  ];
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

export function answer(
  body: Obj,
  pieces = ["北岸", " · 09:35"],
  options?: MessageOptions,
) {
  return messages(
    body,
    [textBlock(pieces)],
    live(pieces[0], pieces[1]),
    options,
  );
}

export function messageCases(
  id: string,
  covers: string,
  wire: Generation,
  api = messagesAPI(),
  note?: string,
  target?: Target,
) {
  return variants(
    id,
    covers,
    both,
    target ?? route("messages", String(wire.body.model)),
    (mode) => nativeGeneration(mode, api, wire),
    note,
  );
}
