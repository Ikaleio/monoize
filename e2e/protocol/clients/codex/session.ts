import {
  close,
  closed,
  live,
  specimen,
  type Obj,
  type Pair,
  type Target,
} from "../../contract";
import { type Plan, dialogue, same } from "../../examples";
import { openaiError } from "../../fixtures/errors";
import { uri, wave } from "../../fixtures/media";
import { functionItem, outputMessage } from "../../fixtures/responses";
import { exchange } from "../../output";
import { text, timed } from "../../responses/common";
import { codexTarget } from "../codex-target";
import {
  another,
  answer,
  ascii,
  backend,
  current,
  dev,
  info,
  initial,
  instant,
  internal,
  model,
  ordinary,
  pair,
  preview,
  proof,
  reading,
  reference,
  requestBody,
  sessionHeaders,
  traceparent,
  tracestate,
  userPrompt,
  type ClientOptions,
} from "./common";
import { additional, call, liteBody, ns, record } from "./history";
import {
  cellCall,
  cellTools,
  lateResult,
  pendingResult,
  poll,
  ready,
} from "./private";

const delta = "cx.delta";
const reset = "cx.reset";
const privateTag = "cx.delta.private";
export const socketTarget = codexTarget(model, "ws", "ws");
const warm = "cx.warmup";
const sameSession = (
  index: number,
  opt: ClientOptions = {},
): ClientOptions => ({
  timestamp: instant * 1000 + 5000 * index,
  ...opt,
});
const fresh = {
  ...userPrompt,
  id: "msg_followup",
  content: [text("Recheck this entry.")],
};
const next = [another];
const history = [...initial, answer.full, ...next];
const lines = (index: number) => ["Response " + index, " arrived."];
const response = (index: number) =>
  outputMessage(lines(index), "msg_socket_" + index, { phase: "final_answer" });

function exchangeAt(
  index: number,
  fields: Obj,
  config: ClientOptions = {},
): Pair {
  const client = sameSession(index, config);
  const request = requestBody("ws", fields, client);
  const wire = backend(
    request,
    [response(index)],
    live("Response", "arrived"),
    { id: "resp_socket_" + index },
  );
  return pair("ws", timed(wire, index), client);
}

function firstTurn(changes: Obj = {}, config: ClientOptions = {}) {
  return pair(
    "ws",
    backend(requestBody("ws", changes, config), [answer], proof, {
      id: "resp_first",
    }),
    config,
  );
}

function chain(
  name: string,
  tags: string,
  plan: Pair[],
  note?: string,
  target: Target = socketTarget,
) {
  return dialogue("codex/ws/" + name, tags, "ws", target, plan, note);
}

function* prewarm(): Plan {
  const metadata = { ...reference, request_kind: "prewarm" };
  const headers = { ...sessionHeaders, [info]: ascii(metadata) };
  const config = { headers, metadata: { ...current, [info]: ascii(metadata) } };
  const regular = {
    headers,
    metadata: {
      ...current,
      ws_request_header_oai_client_session: "sample-owner",
      ws_request_header_traceparent: traceparent,
      ws_request_header_tracestate: tracestate,
    },
  };
  for (const full of [true, false]) {
    const lead = requestBody(
      "ws",
      { generate: false, input: full ? initial : [dev] },
      config,
    );
    const idle = backend(
      lead,
      [],
      { control: "no-output" },
      { id: "resp_prepared", usage: null, complete: { end_turn: false } },
    );
    const second = exchangeAt(
      1,
      {
        input: full ? [] : [userPrompt],
        previous_response_id: "resp_prepared",
      },
      regular,
    );
    const third = exchangeAt(
      2,
      { input: next, previous_response_id: "resp_socket_1" },
      {
        headers,
        metadata: {
          ...current,
          ws_request_header_traceparent:
            "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
        },
      },
    );
    // Sources checked 2026-12-18 · cx.warmup cx.delta cx.metadata.ws
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    yield chain(
      "prewarm-" + (full ? "equal" : "suffix"),
      warm + " " + delta + " cx.metadata.ws",
      [pair("ws", idle, config), second, third],
      "The CLI consumes warmup completion before it submits the first inference. The warmup carries no client-session attribution.",
    );
  }
  const first = firstTurn();
  const prepBody = requestBody(
    "ws",
    { generate: false, input: [another], previous_response_id: "resp_first" },
    { ...config, timestamp: instant * 1000 + 5000 },
  );
  const prep = timed(
    backend(
      prepBody,
      [],
      { control: "no-output" },
      {
        id: "resp_prepared",
        complete: { end_turn: false },
        usage: null,
      },
    ),
    1,
  );
  // Sources checked 2026-12-18 · cx.warmup
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield chain("warm-between-turns", warm, [
    first,
    pair("ws", prep),
    exchangeAt(2, {
      input: [],
      previous_response_id: "resp_prepared",
    }),
  ]);
}

function* reuse(): Plan {
  const inflight = functionItem(
    call.id,
    call.call_id,
    call.name,
    ['{"port": "nor', 'th"}'],
    {
      encrypted_content: call.encrypted_content,
    },
  );
  const prior = pair(
    "ws",
    backend(requestBody("ws"), [reading, inflight], preview, {
      id: "resp_first",
      complete: { end_turn: false },
    }),
  );
  const parent = "resp_first";
  const suffix = { input: [record], previous_response_id: parent };
  for (const [label, extra] of Object.entries({
    perFrame: { request_country: "JP", access_programs: { cyber: "standard" } },
    nullCountry: { request_country: null },
    countryOnly: { request_country: "DE" },
    authorizationOnly: { access_programs: { cyber: "standard" } },
  })) {
    // Sources checked 2026-12-18 · cx.delta cx.delta.metadata
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    yield chain("delta-" + label, delta + " cx.delta.metadata", [
      prior,
      exchangeAt(1, { ...suffix, ...extra }),
      exchangeAt(2, { input: next, previous_response_id: "resp_socket_1" }),
    ]);
  }
  const summary = { effort: "high", summary: "auto" };
  // Sources checked 2026-12-18 · cx.delta cx.delta.metadata
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield chain("delivery-only", delta + " cx.delta.metadata", [
    firstTurn({ reasoning: summary }),
    exchangeAt(
      1,
      {
        input: next,
        reasoning: summary,
        stream_options: { reasoning_summary_delivery: "sequential_cutoff" },
        previous_response_id: parent,
      },
      {
        metadata: {
          ...current,
          ws_request_header_traceparent: traceparent,
          ws_request_header_tracestate: tracestate,
        },
      },
    ),
  ]);
  const changed = {
    ...userPrompt,
    [internal]: { turn_id: "sample_old", create_time: 1_797_999_975.406 },
  };
  // Sources checked 2026-12-18 · cx.delta cx.delta.metadata
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield chain(
    "incidental-metadata",
    delta + " cx.delta.metadata",
    [
      firstTurn({ input: [dev, changed] }),
      exchangeAt(1, { input: next, previous_response_id: parent }),
    ],
    "The CLI can ignore a changed passthrough timestamp during comparison. The downstream wire contains only the suffix.",
  );
  const ordinaryConfig = sameSession(1);
  const lite = timed(
    backend(
      liteBody("ws", [additional, dev, userPrompt], ordinaryConfig),
      [response(1)],
      live("Response", "arrived"),
      { id: "resp_socket_1" },
    ),
    1,
  );
  // Sources checked 2026-12-18 · cx.metadata.ws cx.lite cx.reset
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/tools/src/tool_spec.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
  yield chain("lite-per-frame", "cx.metadata.ws cx.lite " + reset, [
    firstTurn({ parallel_tool_calls: false }),
    pair("ws", lite),
    exchangeAt(2, { parallel_tool_calls: false, input: [dev, fresh] }),
  ]);
}

function* resetCases(): Plan {
  const replacements: Record<string, Obj> = {
    short: { input: [dev] },
    edit: {
      input: [
        { ...dev, content: [text("Use a different file.")] },
        ...history.slice(1),
      ],
    },
    missing: { input: [...initial, another] },
    tool: { tools: [{ ...ordinary, description: "Read a different file." }] },
    parallel: { parallel_tool_calls: false },
    reasoning: { reasoning: { effort: "medium" } },
    cache: { prompt_cache_key: "second-accounting-key" },
    ttl: { prompt_cache_options: { ttl: "12h" } },
    tier: { service_tier: "priority" },
    text: { text: { verbosity: "high" } },
    include: {
      include: ["reasoning.encrypted_content", "output.encrypted_content"],
    },
    model: { model: "gpt-6.2-astra" },
  };
  for (const [label, change] of Object.entries(replacements)) {
    const active: Target =
      label === "model"
        ? { ...socketTarget, models: { "gpt-6.2-astra": "gpt-6.2-astra" } }
        : socketTarget;
    const providerModel = String(change.model ?? model);
    const cfg = {
      metadata: {
        ...current,
        [info]: ascii({
          ...reference,
          model: providerModel,
          reasoning_effort: label === "reasoning" ? "medium" : "high",
        }),
      },
    };
    // Sources checked 2026-12-18 · cx.reset
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
    yield chain(
      "full-" + label,
      reset,
      [firstTurn(), exchangeAt(1, { input: history, ...change }, cfg)],
      "The new create includes its complete input and omits the parent. The existing connection can carry it.",
      active,
    );
  }
  const empty = backend(requestBody("ws"), [answer], proof, { id: "" });
  // Sources checked 2026-12-18 · cx.reset
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
  yield chain(
    "full-empty-id",
    reset,
    [pair("ws", empty), exchangeAt(1, { input: history })],
    "Compatibility probe. The client does not use an empty prior response ID.",
  );
  const failed = backend(
    requestBody("ws"),
    [],
    { control: "no-output" },
    {
      id: "resp_failed",
      status: "failed",
      error: { code: "server_is_overloaded", message: "Busy." },
      complete: { end_turn: false },
      usage: null,
    },
  );
  // Sources checked 2026-12-18 · cx.reset cx.failure
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
  yield specimen(
    "codex/ws/full-after-error",
    reset + " cx.failure",
    "ws",
    socketTarget,
    [
      ...exchange("failed", pair("ws", failed)),
      close("client", "codex"),
      closed("client", "codex"),
      ...exchange(
        "full",
        exchangeAt(1, { input: initial }, { socket: "after-error" }),
      ),
    ],
  );
  const newConfig = { socket: "replacement" };
  // Sources checked 2026-12-18 · cx.reset
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
  yield specimen("codex/ws/reopen", reset, "ws", socketTarget, [
    ...exchange("first", firstTurn()),
    close("provider", "codex", 1000),
    closed("client", "codex", 1000),
    ...exchange("second", exchangeAt(1, { input: history }, newConfig)),
  ]);
}

function* recorded(): Plan {
  const start = [...initial, cellCall, pendingResult];
  const wait = functionItem(poll.id, poll.call_id, poll.name, [poll.arguments]);
  const prior = pair(
    "ws",
    backend(
      requestBody("ws", { input: start, tools: cellTools }),
      [reading, wait],
      preview,
      {
        id: "resp_first",
        complete: { end_turn: false },
      },
    ),
  );
  const full = [
    ...initial,
    cellCall,
    lateResult,
    reading.full,
    wait.full,
    ready,
  ];
  // Sources checked 2026-12-18 · cx.delta.private cx.reset
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
  yield chain(
    "late-result-attachment",
    privateTag + " " + reset,
    [prior, exchangeAt(1, { tools: cellTools, input: full })],
    "A new result observation belongs to a previously sent execution. Only a full replay can update that item.",
  );
  // Sources checked 2026-12-18 · cx.delta.private cx.delta
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield chain("stable-result", privateTag + " " + delta, [
    prior,
    exchangeAt(1, {
      tools: cellTools,
      input: [ready],
      previous_response_id: "resp_first",
    }),
  ]);
  const raw = {
    ...call,
    namespace: ns.name,
    encrypted_function_args: ["port"],
  };
  const response = {
    ...record,
    namespace: ns.name,
    output: [{ type: "encrypted_content", encrypted_content: "enc_result" }],
  };
  const prefix = { ...additional, id: "at_no_tools", tools: [] };
  const first = [prefix, dev, userPrompt, raw, response];
  const params = { tools: [ns], parallel_tool_calls: false };
  const guardian = {
    headers: { ...sessionHeaders, "x-openai-subagent": "guardian" },
    metadata: { ...current, "x-openai-subagent": "guardian" },
  };
  // Sources checked 2026-12-18 · cx.delta.private cx.reset
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
  yield chain(
    "guardian-current-frame",
    privateTag + " " + reset,
    [
      firstTurn({ ...params, input: first }, guardian),
      exchangeAt(
        1,
        { ...params, input: [...first, answer.full, another] },
        guardian,
      ),
    ],
    "The current frame repeats the replay declaration and historical encrypted call. A suffix would omit both.",
  );
}

function* toolAudio(): Plan {
  const recording = {
    type: "input_audio",
    audio_url: uri("audio/wav", wave()),
  };
  const transcript = text("Transcript from the first recording.");
  const supplied = { ...record, output: [transcript, recording] };
  const sonogram = {
    ...another,
    content: [{ type: "input_audio", file_id: "file_user_recording" }],
  };
  const prior = firstTurn({ input: [...initial, call, supplied] });
  const tooMuch = exchangeAt(1, {
    input: [sonogram],
    previous_response_id: "resp_first",
  });
  const error = openaiError(
    "ws",
    "The combined audio input is too large.",
    "input",
    "audio_too_large",
  );
  const rejected = same(
    tooMuch.client,
    error,
    { control: "rejected" },
    tooMuch.upstream,
  );
  const next = { socket: "after-audio" };
  const replay = [
    ...initial,
    call,
    { ...record, output: [transcript] },
    answer.full,
    sonogram,
  ];
  // Sources checked 2026-12-18 · cx.reset cx.history.media cx.delta
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield specimen(
    "codex/ws/audio-after-limit",
    reset + " cx.history.media " + delta,
    "ws",
    socketTarget,
    [
      ...exchange("initial", prior),
      ...exchange("limit", rejected),
      close("client", "codex"),
      closed("client", "codex"),
      ...exchange("replay", exchangeAt(2, { input: replay }, next)),
      ...exchange(
        "suffix",
        exchangeAt(
          3,
          { input: [fresh], previous_response_id: "resp_socket_2" },
          next,
        ),
      ),
    ],
    "The CLI retains the transcript on recovery. The gateway must not perform client-side trimming or its own duplicate replay.",
  );
}

export function* codexSession(): Plan {
  yield* prewarm();
  yield* reuse();
  yield* resetCases();
  yield* recorded();
  yield* toolAudio();
}
