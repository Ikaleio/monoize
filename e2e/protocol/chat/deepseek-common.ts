import { both, live, type Obj } from "../contract";
import {
  type Generation,
  nativeGeneration,
  responsesTarget,
  route,
  variants,
} from "../examples";
import { chat, chatChunk, choice } from "../fixtures/chat";
import { messagesAPI } from "../fixtures/messages";
import { params, service, vendor, type Vendor } from "./vendors";

export const model = "deepseek-flash";

export const pro = "deepseek-v4-pro";

export const profile: Vendor = { target: { dialect: "deepseek" } };

export const beta: Vendor = {
  target: { dialect: "deepseek", base: "/beta" },
  api: { family: "chat", upstreamPath: "/beta/chat/completions" },
};

export const msgAPI = messagesAPI("2023-06-01", undefined, {
  base: "/anthropic",
});

export const filesAPI = messagesAPI("2023-06-01", "files-api-2025-04-14", {
  base: "/anthropic",
});

export const respAPI = {
  family: "responses" as const,
  upstreamPath: "/responses",
};

export const selected = { type: "enabled" };

export const off = { type: "disabled" };

export const active = { role: "user", content: "Read the timetable." };

export const counts = {
  prompt_tokens: 289,
  completion_tokens: 34,
  total_tokens: 323,
  prompt_cache_hit_tokens: 256,
  prompt_cache_miss_tokens: 33,
  prompt_tokens_details: { cached_tokens: 256 },
};

export const fingerprint = "0b9334f78f313928f33c7a1398ca908d";

/** DeepSeek always places usage on the last choice. include_usage controls intermediate nulls. */
export function deep(
  wire: Generation,
  usage: Obj = counts,
  include?: boolean,
  finalDelta?: Obj,
): Generation {
  const meta = {
    id: "0218857d-cc57-4077-a570-28927875ac84",
    system_fingerprint: fingerprint,
  };
  const rows = wire.events.filter(
    (event) => Array.isArray(event.choices) && event.choices.length,
  );
  const events = rows.map((event, i) => {
    const { usage: _usage, ...chunk } = event;
    if (i < rows.length - 1)
      return { ...chunk, ...meta, ...(include ? { usage: null } : {}) };
    const choices = finalDelta
      ? (event.choices as Obj[]).map((c) => ({ ...c, delta: finalDelta }))
      : event.choices;
    return { ...chunk, ...meta, choices, usage };
  });
  return {
    ...wire,
    result: { ...wire.result, ...meta, usage },
    events,
    streamOptions:
      include === undefined ? undefined : { include_usage: include },
  };
}

export function dsChat(
  id: string,
  covers: string,
  wire: Generation,
  config = profile,
) {
  return vendor("deepseek/" + id, covers, wire, config);
}

export function dsMessages(
  id: string,
  covers: string,
  wire: Generation,
  api = msgAPI,
) {
  return variants(
    "chat/deepseek/messages/" + id,
    covers,
    both,
    route("messages", String(wire.body.model), { base: "/anthropic" }),
    (mode) =>
      nativeGeneration(mode, api, {
        ...wire,
        body: { thinking: off, ...wire.body },
      }),
  );
}

export function dsResponses(id: string, covers: string, wire: Generation) {
  return variants(
    "chat/deepseek/responses/" + id,
    covers,
    both,
    {
      ...responsesTarget(String(wire.body.model), "json"),
      dialect: "deepseek",
    },
    (mode) => nativeGeneration(mode, respAPI, wire),
  );
}

export const respCommon = {
  store: false,
  previous_response_id: null,
  parallel_tool_calls: true,
};

export const msgUsage = {
  service_tier: "standard",
  input_tokens: 33,
  cache_creation_input_tokens: 0,
  cache_read_input_tokens: 256,
  output_tokens: 34,
};

export const msgStart = { ...msgUsage, output_tokens: 0 };

export const msgMeta = {
  startUsage: msgStart,
  usage: msgUsage,
  deltaUsage: msgUsage,
};

export const lookup = { name: service, input_schema: params };

export const reminder = {
  role: "latest_reminder",
  content: "2026-12-18,Friday,Taipei,Taiwan,Web,English",
};

export const turns = [
  { role: "latest_reminder", content: "2026-12-17,Thursday,,App,English" },
  active,
  { role: "assistant", content: "Yesterday's timetable." },
  reminder,
  { role: "user", content: "Today?" },
];

export const web = { type: "deepseek_web_search" };

export const read = { type: "deepseek_read_url" };

export const url = "https://example.invalid/trains";

export const page = { url, title: "Schedule", published_at: "18 Dec 2026" };

export const signature = "c2lnbmVkLXBhZ2UtMTA0NA==";

export const source = {
  type: "url",
  url,
  title: page.title,
  snippet: "Train at 9:35",
  site_name: "Train",
  site_icon: null,
  published_at: "2026-12-18T00:00:00Z",
};

export const serverId = "srvtoolu_rl_00_2151229ec11447c892b2d7b77c055054";

export const readCall = {
  index: 0,
  id: serverId,
  type: read.type,
  kind: "read_link",
  action: { type: "read_link", url },
  status: "completed",
  page,
  signature,
};

export const title = "Train timetable";

export const prior = { role: "user", content: "Read " + url };

export const annotation = {
  type: "url_citation",
  url_citation: { url, title: page.title, start_index: 0, end_index: 4 },
};

export const finalText = ["🚉北站车", " 09:35."];

export const serverUsage = {
  ...counts,
  server_tool_use: { tool_search: 0, tool_fetch: 1, tool_image_search: 0 },
};

export function webChat(
  body: Obj,
  call: Obj,
  usage: Obj,
  withThinking: boolean,
  blocked = false,
) {
  const reasoning = "Find a timetable.";
  const step = {
    index: 0,
    ...(withThinking ? { reasoning_content: blocked ? "" : reasoning } : {}),
    calls: [call],
  };
  const final = {
    server_tool_calls: [step],
    ...(blocked ? {} : { annotations: [annotation], title }),
  };
  const finish = blocked ? "content_filter" : "stop";
  const message = {
    role: "assistant",
    content: blocked ? "" : finalText.join(""),
    ...final,
    ...(withThinking && !blocked
      ? { reasoning_content: "Read the time." }
      : {}),
  };
  const wire = chat(body, finalText, { message, finish });
  const { signature: _signature, ...receipt } = call;
  const start = {
    index: 0,
    id: call.id,
    type: call.type,
    kind: call.kind,
    action: call.action,
  };
  const emit = (delta: Obj, server_tool_event?: Obj) =>
    chatChunk(model, [
      { ...choice(delta), ...(server_tool_event ? { server_tool_event } : {}) },
    ]);
  wire.events = [
    emit({ role: "assistant", content: "" }),
    ...(withThinking ? [emit({ reasoning_content: reasoning })] : []),
    emit({}, { type: "step_reasoning_done", step: 0 }),
    emit({}, { type: "call_started", step: 0, call: start }),
    emit({}, { type: "call_completed", step: 0, call: receipt }),
    ...(withThinking ? [emit({ reasoning_content: "Read the time." })] : []),
    ...finalText.map((content) => emit({ content })),
    chatChunk(model, [choice(final, finish)]),
  ];
  wire.gate = live("北站", "09:35");
  return deep(wire, usage, true);
}

export const msgTools = [{ type: read.type, name: read.type }];

export const readBlock = {
  type: "server_tool_use",
  id: serverId,
  name: read.type,
  input: { action: "read_link", url },
  caller: { type: "direct" },
  kind: "read_link",
};

export const resultBlock = {
  type: "web_fetch_tool_result",
  tool_use_id: serverId,
  kind: "read_link",
  signature,
  content: {
    type: "web_fetch_result",
    url,
    published_at: page.published_at,
    content: {
      type: "document",
      title: page.title,
      source: { type: "text", media_type: "text/plain", data: "" },
    },
  },
};

export const readItem = {
  type: "web_search_call",
  id: serverId,
  status: "completed",
  kind: "read_link",
  signature,
  page,
  action: { type: "open_page", url },
};

export const webCounts = {
  ...msgUsage,
  server_tool_use: {
    web_fetch_requests: 1,
    web_search_requests: 0,
    tool_search: 0,
    tool_fetch: 1,
    tool_image_search: 0,
  },
};
