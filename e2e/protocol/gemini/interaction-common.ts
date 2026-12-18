import {
  both,
  data,
  json,
  live,
  stream,
  type Gate,
  type Mode,
  type Obj,
  type Pair,
} from "../contract";
import { route, same, variants } from "../examples";
import { b64 } from "../fixtures/media";
import { hydrogen, question } from "./common";
import { google } from "./jobs";

export const url = "/v1beta/interactions";

export const modelTag = "gem.interaction.model";

export const toolTag = "gem.interaction.tool";

export const contentTag = "gem.interaction.content";

export const streamTag = "gem.interaction.stream";

export const first = "v1_interaction42";

export const second = "v1_interaction43";

export const sig = b64("ix-signature");

export const source = "https://example.invalid/timetable";

export const created = "2026-12-10T04:35:13Z";

export const updated = "2026-12-10T04:35:14Z";

export const model = (q: Obj) => route("gemini", String(q.model));

export const phrase = (text: string, extra: Obj = {}) => ({
  type: "text",
  text,
  ...extra,
});

const step = (type: string, ...content: Obj[]) => ({ type, content });

export const user = (...parts: Obj[]) => step("user_input", ...parts);

export const output = (...parts: Obj[]) => step("model_output", ...parts);

export const query = (
  input: unknown = question,
  extra: Obj = {},
  model = hydrogen,
) => ({ model, input, ...extra });

export const count = (n: number, m: number, t: number, tool = 0) => ({
  total_input_tokens: n,
  total_output_tokens: m,
  total_thought_tokens: t,
  total_cached_tokens: 0,
  total_tool_use_tokens: tool,
  total_tokens: n + m + t + tool,
});

export const usage = count(54, 8, 0);

export const normal = [phrase("North"), phrase(" pier.")];

export const textGate = live("North", "pier");

export const event = (event_type: string, obj: Obj) =>
  data({ event_type, ...obj }, event_type);

export const delta = (index: number, delta: Obj, extra: Obj = {}) =>
  event("step.delta", { index, delta, ...extra });

const end = data("[DONE]", "done");

export const open = (model: unknown, id = first) => [
  event("interaction.created", {
    interaction: { object: "interaction", id, status: "in_progress", model },
  }),
  event("interaction.status_update", {
    interaction_id: id,
    status: "in_progress",
  }),
];

export const finish = (interaction: Obj) => [
  event("interaction.completed", { interaction }),
  end,
];

interface Item {
  initial: Obj;
  full: Obj;
  deltas: Obj[];
  stop?: Obj;
}

export const generated = (
  content: Obj[],
  deltas = content,
  stop?: Obj,
): Item => ({
  initial: { type: "model_output" },
  full: output(...content),
  deltas,
  stop,
});

export const reply = generated([phrase("North pier.")], normal);

export const thinking = (expose: boolean): Item => ({
  initial: { type: "thought" },
  full: {
    type: "thought",
    signature: sig,
    ...(expose
      ? { summary: [phrase("Compare docks."), phrase("Review times.")] }
      : {}),
  },
  deltas: [
    ...(expose
      ? [
          { type: "thought_summary", content: phrase("Compare docks.") },
          { type: "thought_summary", content: phrase("Review times.") },
        ]
      : []),
    { type: "thought_signature", signature: sig },
  ],
});

export const stepEvents = (item: Item, index: number) => [
  event("step.start", { index, step: item.initial }),
  ...item.deltas.map((part) => delta(index, part)),
  event("step.stop", { index, ...item.stop }),
];

export const summary = (model: unknown, extra: Obj = {}) => ({
  object: "interaction",
  id: first,
  model,
  created,
  updated,
  status: "completed",
  usage,
  service_tier: "standard",
  ...(extra.id === second
    ? { created: "2026-12-10T04:35:15Z", updated: "2026-12-10T04:35:16Z" }
    : {}),
  ...extra,
});

interface Options {
  path?: string;
  extra?: Obj;
  explicit?: boolean;
}

export function interaction(
  mode: Mode,
  q: Obj,
  items: Item[] = [reply],
  gate: Gate = textGate,
  options: Options = {},
): Pair {
  const { path = url, extra, explicit } = options;
  const state = summary(q.model, extra);
  if (mode === "json") {
    const body = explicit ? { ...q, stream: false } : q;
    return same(
      google(path, body),
      json({ ...state, steps: items.map((i) => i.full) }),
    );
  }
  const frames = [
    ...open(q.model, String(state.id)),
    ...items.flatMap(stepEvents),
    ...finish(state),
  ];
  return same(
    google(path, { ...q, stream: true }),
    stream("sse", frames, { fragment: true }),
    gate,
  );
}

export function cases(
  id: string,
  tag: string,
  q: Obj,
  items: Item[] = [reply],
  gate = textGate,
  options: Options = {},
  note?: string,
) {
  return variants(
    "gemini/interaction/" + id,
    tag,
    both,
    model(q),
    (mode) => interaction(mode, q, items, gate, options),
    note,
  );
}

export const tool = {
  type: "function",
  name: "departure",
  description: "Read a time for one pier.",
  parameters: {
    type: "object",
    properties: { port: { type: "string" }, index: { type: "integer" } },
    required: ["port"],
  },
};

export const id = "departure_1";

export const id2 = "departure_2";

export const fc = (id: string, port: string, split: boolean): Item => ({
  initial: { type: "function_call", id, name: tool.name, arguments: {} },
  full: {
    type: "function_call",
    id,
    name: tool.name,
    arguments: { port, index: 0 },
  },
  deltas: (split
    ? ['{"port":"', port, '","index":0}']
    : ['{"port":"' + port + '","index":0}']
  ).map((args) => ({
    type: "arguments_delta",
    arguments: args,
  })),
});

export const fr = (call_id: string, result: unknown, is_error = false) => ({
  type: "function_result",
  name: tool.name,
  call_id,
  result,
  is_error,
});
