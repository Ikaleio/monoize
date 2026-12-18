import { live, type Headers, type Obj, type Observation } from "../../contract";
import {
  type Generation,
  type Plan,
  nativeGeneration,
  variants,
} from "../../examples";
import {
  astra,
  outputMessage,
  responses,
  type Item,
  type ResponseOptions,
} from "../../fixtures/responses";
import { object } from "../../output";
import { text, timeTool } from "../../responses/common";
import {
  codexAPI,
  codexModes,
  codexTarget,
  type CodexMode,
} from "../codex-target";

export const session = "019b1034-2564-7c0a-8130-3c978321f9da";
export const thread = "019b1034-268b-72f8-86b9-82a547351a31";
export const windowId = thread + ":1";
export const installation = "3b68be19-b12b-41b7-a86f-867aac97fd60";
export const turnId = "019b1036-9385-70f6-a185-363810af24fd";
export const secondTurn = "019b1038-5310-7c01-a043-8b80a2a741b5";
export const parent = "019b1030-b234-7c6a-bdb0-e27e6780ad44";
export const previousTurn = "019b1033-b672-7631-bf15-27421be37161";
export const traceparent =
  "00-3c88ef1a6234ef001aab3388cdd53b3a-aeee19112112ca31-01";
export const tracestate = "sample=opaque,tenant=9";
export const state = "turn-opaque/segment-01==";
export const excluded =
  "delta.sequence_number,reasoning.added.encrypted_content";
export const model = astra;
export const instant = 1_798_000_120;
export const budget = {
  input_tokens: 712,
  input_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
  output_tokens: 157,
  output_tokens_details: { reasoning_tokens: 135 },
  total_tokens: 869,
  codex_rollout_budget_units: 0.8125,
};
export const internal = "internal_chat_message_metadata_passthrough";
export const info = "x-codex-turn-metadata";
export const startTime = "x-codex-ws-stream-request-start-ms";

export function ascii(value: unknown) {
  return JSON.stringify(value).replace(
    /[^\x20-\x7e]/g,
    (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"),
  );
}

export const identity = {
  installation_id: installation,
  session_id: session,
  thread_id: thread,
  agent_name: "/root",
  turn_id: turnId,
  window_id: windowId,
  window_number: 1,
  context_window_id: "019b1036-a721-767e-9600-fdc23a35c731",
  request_kind: "turn",
  history_initialization: "new",
};
export const reference = {
  ...identity,
  thread_source: "cli",
  turn_started_at_unix_ms: instant * 1000 - 1500,
  model,
  reasoning_effort: "high",
  node_repl_disabled: false,
  auto_review_enabled: false,
  node_repl_auto_review_required: false,
};
export const current = {
  "x-codex-installation-id": installation,
  session_id: session,
  thread_id: thread,
  "x-codex-window-id": windowId,
  turn_id: turnId,
  [info]: ascii(reference),
};

export const sessionHeaders = {
  originator: "codex_cli_rs",
  "x-client-request-id": thread,
  "thread-id": thread,
  "session-id": session,
  "x-codex-installation-id": installation,
  "x-codex-window-id": windowId,
  [info]: ascii(reference),
  "x-codex-beta-features": "remote_compaction_v2",
  "x-codex-exclude": "tools,usage.attribution",
  "x-codex-exclude-stream-fields": excluded,
  "x-codex-routing-hint": "model=" + model,
};

export const quotas = {
  "x-codex-primary-used-percent": "12.75",
  "x-codex-primary-reset-at": "1798000419",
  "x-codex-primary-window-minutes": "300",
  "x-codex-secondary-used-percent": "68.5",
  "x-codex-secondary-reset-at": "1798500312",
  "x-codex-secondary-window-minutes": "10080",
  "x-codex-credits-has-credits": "true",
  "x-codex-credits-unlimited": "false",
  "x-codex-credits-balance": "12.30000",
  "x-codex-limit-name": "Test traffic",
  "x-codex-example-primary-used-percent": "87",
  "x-codex-example-primary-reset-at": "1798000430",
  "x-codex-example-primary-window-minutes": "60",
  "x-codex-example-limit-name": "Sample tier",
};
export const received = {
  "x-request-id": "req_cx_01",
  "openai-model": model,
  "x-models-etag": '"models-v42"',
  "x-reasoning-included": "true",
  ...quotas,
};

export const dev = {
  type: "message",
  role: "developer",
  id: "msg_cxbase",
  content: [text("Read only the supplied synthetic example.")],
  [internal]: { content_item_kinds: ["model.base_instructions"] },
};
export const userPrompt = {
  type: "message",
  role: "user",
  id: "msg_cxuser",
  content: [text("读取北岸的时刻表 🚢\n")],
};
export const another = {
  type: "message",
  role: "user",
  id: "msg_cxnext",
  content: [text("Show the return trip.")],
};
export const initial = [dev, userPrompt];
export const words = ["北岸出发", " 09:35。"];
export const answer = outputMessage(words, "msg_cxanswer", {
  phase: "final_answer",
});
export const reading = outputMessage(
  ["Checking", " the visible example."],
  "msg_preview",
  { phase: "commentary" },
);
export const preview = live("Checking", "visible");
export const proof = live("北岸", "09:35");
export const ordinary = { ...timeTool, strict: false };
export const baseBody = {
  model,
  stream: true,
  input: initial,
  tools: [ordinary],
  tool_choice: "auto",
  parallel_tool_calls: true,
  reasoning: { effort: "high" },
  store: false,
  include: ["reasoning.encrypted_content"],
  prompt_cache_key: session,
  text: { verbosity: "medium" },
};

export interface ClientOptions {
  headers?: Headers;
  absent?: string[];
  metadata?: Headers;
  /** The actual socket headers remain fixed across creates. */
  socket?: string;
  direct?: boolean;
  compression?: boolean;
  timestamp?: number;
  noTiming?: boolean;
}

export function requestBody(
  mode: CodexMode,
  changes: Obj = {},
  config: ClientOptions = {},
): Obj {
  const fields = {
    ...(config.metadata ?? current),
    ...(mode === "ws" && !config.noTiming
      ? { [startTime]: String(config.timestamp ?? instant * 1000) }
      : {}),
  };
  return { ...baseBody, client_metadata: fields, ...changes };
}

export function api(mode: CodexMode, config: ClientOptions = {}) {
  return {
    ...codexAPI(mode, config.headers ?? sessionHeaders, config.direct),
    ...(mode === "ws" ? { socket: config.socket ?? "codex" } : {}),
    ...(mode === "sse" && config.compression
      ? { encoding: "zstd" as const }
      : {}),
  };
}

export function pair(
  mode: CodexMode,
  wire: Generation,
  config: ClientOptions = {},
) {
  const plan = nativeGeneration(mode, api(mode, config), wire);
  plan.upstream.absentHeaders = [
    ...(config.absent ?? []),
    ...(mode === "sse" ? ["openai-beta"] : []),
  ];
  return plan;
}

function omitTools(snapshot: Obj): Obj {
  const { tools: _tools, ...kept } = snapshot;
  return kept;
}

/** Apply only the fields explicitly negotiated by the synthetic CLI. */
export function excludedFields(
  wire: Generation,
  policy = excluded,
  fields = "tools,usage.attribution",
) {
  const events = wire.events.map((event) => {
    const next = { ...event };
    if (
      policy.includes("delta.sequence_number") &&
      (event.type === "response.output_text.delta" ||
        event.type === "response.custom_tool_call_input.delta")
    )
      delete next.sequence_number;
    if (
      policy.includes("reasoning.added.encrypted_content") &&
      event.type === "response.output_item.added" &&
      object(event.item).type === "reasoning"
    ) {
      const { encrypted_content: _cipher, ...added } = object(event.item);
      next.item = added;
    }
    if (fields.split(",").includes("tools") && event.response)
      next.response = omitTools(object(event.response));
    return next;
  });
  return {
    ...wire,
    events,
    result: fields.split(",").includes("tools")
      ? omitTools(wire.result)
      : wire.result,
  };
}

export function backend(
  body: Obj,
  items: Item[] = [answer],
  gate: Observation = proof,
  options: ResponseOptions = {},
): Generation {
  const response = responses(body, items, gate, {
    ...options,
    id: options.id ?? "resp_cx01",
    usage: options.usage === undefined ? budget : options.usage,
    common: {
      reasoning: body.reasoning,
      previous_response_id: body.previous_response_id ?? null,
      ...(body.prompt_cache_key !== undefined
        ? { prompt_cache_key: body.prompt_cache_key }
        : {}),
      ...(body.text !== undefined ? { text: body.text } : {}),
      ...(body.service_tier ? { service_tier: body.service_tier } : {}),
      ...options.common,
    },
    complete: { end_turn: true, ...options.complete },
  });
  return excludedFields(response);
}

export function profile(
  id: string,
  tags: string,
  build: (mode: CodexMode) => Generation,
  config: ClientOptions = {},
  note?: string,
  slug = model,
) {
  return variants(
    "codex/" + id,
    tags,
    codexModes,
    (mode) => codexTarget(slug, mode, mode === "ws" ? "ws" : "sse"),
    (mode) => pair(mode, build(mode), config),
    note,
  );
}

export function* basic(
  id: string,
  tags: string,
  changes: Obj = {},
  config: ClientOptions = {},
  note?: string,
): Plan {
  const level = object(changes.reasoning).effort;
  if (
    !config.metadata &&
    (level !== undefined || changes.model !== undefined)
  ) {
    const data = ascii({
      ...reference,
      model: changes.model ?? model,
      reasoning_effort:
        level === "disabled" ? "persistent" : String(level ?? "high"),
    });
    config = {
      ...config,
      metadata: { ...current, [info]: data },
      headers: { ...(config.headers ?? sessionHeaders), [info]: data },
    };
  }
  // Shared Codex CLI 0.178.0 wiring checked 2026-12-18. Each caller cites its own request fields.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield* profile(
    id,
    tags,
    (mode) =>
      backend(
        requestBody(mode, changes, config),
        [outputMessage(words, "msg_cxreply", { phase: "final_answer" })],
        proof,
      ),
    config,
    note,
    String(changes.model ?? model),
  );
}
