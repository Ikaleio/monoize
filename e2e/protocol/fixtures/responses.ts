import {
  live,
  responseModes,
  type Headers,
  type Obj,
  type Observation,
  type Target,
} from "../contract";
import {
  type Generation,
  type Interface,
  nativeGeneration,
  responsesTarget,
  variants,
} from "../examples";

export const responsesAPI: Interface = { family: "responses" };
export const basicResponses = "gpt-4.1";
export const astra = "gpt-6.3-astra";
export const responseUsage = {
  input_tokens: 29,
  input_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
  output_tokens: 9,
  output_tokens_details: { reasoning_tokens: 0 },
  total_tokens: 38,
};

export function responseInput(
  input: unknown,
  extra: Obj = {},
  model = basicResponses,
) {
  return { model, input, ...extra };
}

export interface Item {
  full: Obj;
  added: Obj;
  /** The caller supplies the events between item.added and item.done. */
  inner: Obj[];
}

export function item(full: Obj, added: Obj = full, inner: Obj[] = []): Item {
  return { full, added, inner };
}

export function itemEvents(value: Item, output_index: number): Obj[] {
  return [
    { type: "response.output_item.added", output_index, item: value.added },
    ...value.inner.map((e) => ({ output_index, ...e })),
    { type: "response.output_item.done", output_index, item: value.full },
  ];
}

export interface Part {
  full: Obj;
  start: Obj;
  inner: Obj[];
}

export function outputText(
  pieces: string[],
  annotations: Obj[] = [],
  logprobs?: Obj[][],
): Part {
  const text = pieces.join("");
  const probabilities = logprobs?.flat() ?? [];
  const eventProbabilities = logprobs?.map((group) =>
    group.map(({ token, logprob, top_logprobs }) => ({
      token,
      logprob,
      ...(Array.isArray(top_logprobs)
        ? {
            top_logprobs: top_logprobs.map(({ token, logprob }) => ({
              token,
              logprob,
            })),
          }
        : {}),
    })),
  );
  const full = {
    type: "output_text",
    text,
    annotations,
    ...(logprobs ? { logprobs: probabilities } : {}),
  };
  const start = {
    type: "output_text",
    text: "",
    annotations: [],
    ...(logprobs ? { logprobs: [] } : {}),
  };
  const inner = [
    ...pieces.map((delta, i) => ({
      type: "response.output_text.delta",
      delta,
      logprobs: eventProbabilities?.[i] ?? [],
    })),
    ...annotations.map((annotation, annotation_index) => ({
      type: "response.output_text.annotation.added",
      annotation_index,
      annotation,
    })),
    {
      type: "response.output_text.done",
      text,
      logprobs: eventProbabilities?.flat() ?? [],
    },
  ];
  return { full, start, inner };
}

export function refusal(pieces: string[]): Part {
  return {
    full: { type: "refusal", refusal: pieces.join("") },
    start: { type: "refusal", refusal: "" },
    inner: [
      ...pieces.map((delta) => ({ type: "response.refusal.delta", delta })),
      { type: "response.refusal.done", refusal: pieces.join("") },
    ],
  };
}

export function assistant(id: unknown, parts: Part[], extra: Obj = {}): Item {
  const head = { type: "message", role: "assistant", id, ...extra };
  const full = {
    status: "completed",
    ...head,
    content: parts.map((p) => p.full),
  };
  const added = { ...head, status: "in_progress", content: [] };
  const inner = parts.flatMap((part, content_index) => {
    const keys = { item_id: id, content_index };
    return [
      { type: "response.content_part.added", ...keys, part: part.start },
      ...part.inner.map((e) => ({ ...keys, ...e })),
      { type: "response.content_part.done", ...keys, part: part.full },
    ];
  });
  return { full, added, inner };
}

export const outputMessage = (
  pieces: string[],
  id: unknown = "msg_respWire46",
  extra?: Obj,
) => assistant(id, [outputText(pieces)], extra);

export function functionItem(
  id: unknown,
  call_id: string,
  name: string,
  pieces: string[],
  extra: Obj = {},
): Item {
  const header = { type: "function_call", id, call_id, name, ...extra };
  return item(
    { status: "completed", ...header, arguments: pieces.join("") },
    { ...header, status: "in_progress", arguments: "" },
    [
      ...pieces.map((delta) => ({
        type: "response.function_call_arguments.delta",
        item_id: id,
        delta,
      })),
      {
        type: "response.function_call_arguments.done",
        item_id: id,
        arguments: pieces.join(""),
      },
    ],
  );
}

export function customItem(
  id: unknown,
  call_id: string,
  name: string,
  pieces: string[],
  extra: Obj = {},
): Item {
  const header = { type: "custom_tool_call", id, call_id, name, ...extra };
  return item({ ...header, input: pieces.join("") }, { ...header, input: "" }, [
    ...pieces.map((delta) => ({
      type: "response.custom_tool_call_input.delta",
      item_id: id,
      delta,
    })),
    {
      type: "response.custom_tool_call_input.done",
      item_id: id,
      input: pieces.join(""),
    },
  ]);
}

export function reasoningItem(
  id: unknown,
  summaries: string[][],
  extra: Obj = {},
): Item {
  const summary = summaries.map((pieces) => ({
    type: "summary_text",
    text: pieces.join(""),
  }));
  return item(
    { type: "reasoning", id, summary, ...extra },
    { type: "reasoning", id, summary: [] },
    summaries.flatMap((pieces, summary_index) => {
      const keys = { item_id: id, summary_index };
      return [
        {
          type: "response.reasoning_summary_part.added",
          ...keys,
          part: { type: "summary_text", text: "" },
        },
        ...pieces.map((delta) => ({
          type: "response.reasoning_summary_text.delta",
          ...keys,
          delta,
        })),
        {
          type: "response.reasoning_summary_text.done",
          ...keys,
          text: pieces.join(""),
        },
        {
          type: "response.reasoning_summary_part.done",
          ...keys,
          part: summary[summary_index],
        },
      ];
    }),
  );
}

export interface ResponseOptions {
  id?: unknown;
  created?: unknown;
  completed?: unknown;
  model?: string;
  status?: "completed" | "incomplete" | "failed";
  incomplete?: string;
  error?: Obj;
  usage?: Obj | null;
  common?: Obj;
  complete?: Obj;
  start?: Obj;
  before?: Obj[];
  after?: Obj[];
  streamOptions?: Obj;
  headers?: Headers;
  replyHeaders?: Headers;
  fragment?: boolean;
}

export function numbered(events: Obj[], first = 0): Obj[] {
  return events.map((event, index) => ({
    ...event,
    sequence_number: first + index,
  }));
}

/** The wire response has no SDK-only output_text accessor. */
export function responses(
  body: Obj,
  items: Item[],
  gate: Observation,
  options: ResponseOptions = {},
): Generation {
  const {
    id = "resp_07wireD4",
    model = String(body.model),
    created = 1_798_000_120,
    status = "completed",
    completed = status === "completed" ? 1_798_000_121 : null,
    usage = responseUsage,
  } = options;
  const base = {
    id,
    object: "response",
    created_at: created,
    model,
    access_programs: body.access_programs ?? null,
    error: null,
    incomplete_details: null,
    instructions: body.instructions ?? null,
    metadata: body.metadata ?? {},
    parallel_tool_calls: body.parallel_tool_calls ?? true,
    temperature: body.temperature ?? 1,
    top_p: body.top_p ?? 1,
    tool_choice: body.tool_choice ?? "auto",
    tools: body.tools ?? [],
    ...options.common,
  };
  const opening = {
    ...base,
    status: "in_progress",
    output: [],
    completed_at: null,
    usage: null,
    ...options.start,
  };
  const result = {
    ...base,
    status,
    completed_at: completed,
    output: items.map((i) => i.full),
    usage,
    ...(options.incomplete
      ? { incomplete_details: { reason: options.incomplete } }
      : {}),
    ...(options.error ? { error: options.error } : {}),
    ...options.complete,
  };
  const events = numbered([
    { type: "response.created", response: opening },
    { type: "response.in_progress", response: opening },
    ...(options.before ?? []),
    ...items.flatMap(itemEvents),
    ...(options.after ?? []),
    { type: "response." + status, response: result },
  ]);
  return {
    body,
    result,
    events,
    gate,
    streamOptions: options.streamOptions,
    headers: options.headers,
    replyHeaders: options.replyHeaders,
    fragment: options.fragment,
  };
}

export function respond(
  body: Obj,
  pieces = ["北岸", " · 09:35"],
  options?: ResponseOptions,
  messageId?: unknown,
) {
  return responses(
    body,
    [outputMessage(pieces, messageId)],
    live(pieces[0], pieces[1]),
    options,
  );
}

export function responseCases(
  id: string,
  covers: string,
  wire: Generation,
  api = responsesAPI,
  note?: string,
  target?: Partial<Target>,
) {
  return variants(
    id,
    covers,
    responseModes,
    (mode) => ({
      ...responsesTarget(String(wire.body.model), mode),
      ...target,
    }),
    (mode) => nativeGeneration(mode, api, wire),
    note,
  );
}
