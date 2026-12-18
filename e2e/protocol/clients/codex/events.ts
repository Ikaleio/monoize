import { live, signal, type Obj } from "../../contract";
import { type Plan, dialogue } from "../../examples";
import {
  customItem,
  functionItem,
  outputMessage,
  reasoningItem,
} from "../../fixtures/responses";
import { codexModes, codexTarget } from "../codex-target";
import {
  answer,
  backend,
  budget,
  initial,
  internal,
  model,
  ordinary,
  pair,
  preview,
  profile,
  proof,
  reading,
  received,
  requestBody,
  sessionHeaders,
  turnId,
  words,
} from "./common";
import { free } from "./history";

const events = "cx.events.meta";
const terminal = "cx.events.terminal";
const failed = "cx.events.failure";
const socket = "cx.events.ws";
const use_cases = ["cyber"];
const reasons = ["user_risk"];
const risk = { use_cases, reasons };
const treatment = {
  ...received,
  "x-codex-safety-buffering-enabled": "true",
  "x-codex-safety-buffering-faster-model": "gpt-fast-header",
};
const release = {
  type: "response.metadata",
  metadata: { type: "safety_buffering_released" },
};
const marker = {
  type: "response.metadata",
  metadata: { type: "safety_buffering", ...risk },
};

function* metadata(): Plan {
  // Sources checked 2026-12-18 · cx.events.meta cx.events.terminal
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
  yield* profile("metadata/ordering", events + " " + terminal, (mode) => {
    const wire = backend(requestBody(mode), [answer], proof, {
      replyHeaders: received,
    });
    const first = wire.events[0];
    const item = {
      ...first,
      headers: { "OpenAI-Model": "older-choice" },
      response: {
        ...wire.result,
        status: "in_progress",
        completed_at: null,
        output: [],
        usage: null,
        headers: { "X-OpenAI-Model": [model, "fallback"] },
      },
    };
    return {
      ...wire,
      events: [
        item,
        {
          type: "response.metadata",
          response_id: wire.result.id,
          headers: { "openai-model": [model] },
          metadata: {
            openai_verification_recommendation: [
              "trusted_access_for_cyber",
              "trusted_access_for_cyber",
              "future_check",
            ],
            openai_chatgpt_moderation_metadata: {
              presentation: "inline",
              extra: { rank: 7 },
            },
          },
        },
        ...wire.events.slice(1),
      ],
    };
  });
  yield* metadataBuffering();
}

function* metadataBuffering(): Plan {
  for (const [key, value] of Object.entries({
    missing: risk,
    clear: { ...risk, retry_model: null },
    explicit: { ...risk, retry_model: "gpt-fast-wire" },
  })) {
    // Sources checked 2026-12-18 · cx.events.meta
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    yield* profile("metadata/buffering-" + key, events, (mode) => {
      const response = backend(requestBody(mode), [answer], proof, {
        replyHeaders: treatment,
        before: [
          ...(mode === "ws"
            ? [{ type: "codex.response.metadata", headers: treatment }]
            : []),
          marker,
          {
            type: "response.metadata",
            metadata: { ...risk, type: "safety_buffering" },
            safety_buffering: value,
          },
          release,
        ],
      });
      return {
        ...response,
        events: response.events.map((e) =>
          e.type === "response.created"
            ? { ...e, safety_buffering: false }
            : e.type === "response.output_text.delta"
              ? { ...e, safety_buffering: value }
              : e,
        ),
      };
    });
  }
  for (const requires_review of [true, false]) {
    const call = functionItem("fc_assess", "call_assess", ordinary.name, [
      '{"port":"nor',
      'th"}',
    ]);
    const indication = {
      type: "response.metadata",
      response_id: "resp_assessment",
      metadata: {
        guardian: { item_id: "fc_assess", requires_review },
      },
    };
    call.inner.push(indication);
    // Sources checked 2026-12-18 · cx.events.meta
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    yield* profile("metadata/review-" + requires_review, events, (mode) => {
      const sample = backend(requestBody(mode), [reading, call], preview, {
        id: "resp_assessment",
        complete: { end_turn: false },
      });
      return {
        ...sample,
        events: sample.events.map((event) =>
          event.type === "response.metadata" ? indication : event,
        ),
      };
    });
  }
  const headers = { ...received, "x-codex-safety-buffering-enabled": "false" };
  // Sources checked 2026-12-18 · cx.events.meta
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
  yield* profile("metadata/release", events, (mode) =>
    backend(requestBody(mode), [answer], proof, {
      replyHeaders: headers,
      before: [
        ...(mode === "ws"
          ? [{ type: "codex.response.metadata", headers }]
          : []),
        { ...marker, safety_buffering: null },
        { ...marker, safety_buffering: false },
        release,
      ],
    }),
  );
}

function* increments(): Plan {
  const tag = "cx.events.extensions";
  // Sources checked 2026-12-18 · cx.events.extensions cx.events.terminal
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs#L415-L598
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
  yield* profile("events/sparse", tag + " " + terminal, (mode) => {
    const wire = backend(requestBody(mode));
    const compact = { id: "resp_cx01", usage: budget, end_turn: true };
    return {
      ...wire,
      result: compact,
      events: [
        { type: "response.created", response: { id: "resp_cx01" } },
        { type: "response.output_item.added", item: answer.added },
        {
          type: "response.new_tool_event",
          delta: words[0],
          opaque: { data: null, version: 2 },
        },
        { type: "response.output_text.delta", delta: "" },
        { type: "response.output_text.delta", delta: words[0] },
        { type: "response.output_text.delta", delta: words[1] },
        { type: "response.output_item.done", item: answer.full },
        { type: "response.completed", response: compact },
      ],
    };
  });
  for (const keys of ["item", "call", "both"]) {
    const call = customItem(
      "ctc_item",
      "call_custom",
      free.name,
      ["north,", "575"],
      { status: "completed" },
    );
    // Sources checked 2026-12-18 · cx.events.terminal
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    yield* profile("events/custom-" + keys, terminal, (mode) => {
      const wire = backend(
        requestBody(mode, { tools: [free] }),
        [call],
        live(signal("north", "arguments"), signal("575", "arguments")),
        { complete: { end_turn: false } },
      );
      return {
        ...wire,
        events: wire.events.map((event) => {
          if (event.type !== "response.custom_tool_call_input.delta")
            return event;
          return {
            type: event.type,
            delta: event.delta,
            ...(keys !== "call" ? { item_id: "ctc_item" } : {}),
            ...(keys !== "item" ? { call_id: "call_custom" } : {}),
          };
        }),
      };
    });
  }
  const id = "rs_increment";
  const reason = reasoningItem(
    id,
    [
      ["Compare", " the examples."],
      ["Read", " the board."],
    ],
    {
      encrypted_content: "cipher_opaque_done",
      content: [{ type: "reasoning_text", text: "Fixture detail." }],
    },
  );
  reason.inner.push(
    {
      type: "response.reasoning_text.delta",
      item_id: id,
      content_index: 0,
      delta: "Fixture",
    },
    {
      type: "response.reasoning_text.delta",
      item_id: id,
      content_index: 0,
      delta: " detail.",
    },
  );
  // Sources checked 2026-12-18 · cx.events.terminal
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
  yield* profile("events/summary-indices", terminal, (mode) =>
    backend(
      requestBody(mode, {
        reasoning: { effort: "high", summary: "auto" },
      }),
      [reason, answer],
      live(signal("Fixture", "reasoning"), signal("detail", "reasoning")),
    ),
  );
  const unknown = {
    type: "response.opaque_observation",
    data: { fields: [null, "", "0002", false] },
  };
  // Sources checked 2026-12-18 · cx.events.extensions
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs#L415-L598
  yield* profile("events/new-extension", tag, (mode) =>
    backend(requestBody(mode), [answer], proof, { before: [unknown] }),
  );
}

function* accounting(): Plan {
  const retained = { ...sessionHeaders, "x-codex-exclude": "tools" };
  const config = { headers: retained };
  for (const [label, units, amount] of [
    ["zero", 0, "0.0000"],
    ["fraction", 3.125, "0.12345678901234567890"],
    ["integer", 17, null],
  ] as const) {
    // Sources checked 2026-12-18 · cx.events.terminal
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    yield* profile(
      "usage/" + label,
      terminal,
      (mode) =>
        backend(requestBody(mode), [answer], proof, {
          usage: {
            ...budget,
            codex_rollout_budget_units: units,
            attribution: { group: "synthetic", tokens: 28 },
          },
          complete: {
            usage_metadata: {
              amount,
              metadata: { sku: "synthetic", extra: [0, false] },
            },
            end_turn: true,
          },
        }),
      config,
      "Preserve the raw attribution and separate metadata. CLI presentation may combine these records.",
    );
  }
  const transformations = [
    "organization_mismatch",
    "end_user_mismatch",
    "model_mismatch",
    "prefix_mismatch",
    "turn_boundary",
    "prefix_mismatch",
    "new_cause",
  ].map((reason, index) => ({
    type: "reasoning",
    id: "rs_" + index,
    action: "removed",
    reason,
  }));
  const prior = transformations.map(({ id }) => ({
    type: "reasoning",
    id,
    summary: [],
    encrypted_content: "cipher_" + id,
  }));
  // Sources checked 2026-12-18 · cx.events.terminal
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
  yield* profile("usage/transformations", terminal, (mode) =>
    backend(
      requestBody(mode, { input: [...initial, ...prior] }),
      [answer],
      proof,
      {
        complete: { input_transformations: transformations },
      },
    ),
  );
  // Sources checked 2026-12-18 · cx.events.terminal
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
  yield* profile("usage/partial-fields", terminal, (mode) => {
    const wire = backend(requestBody(mode), [answer], proof, {
      usage: { input_tokens: 18, output_tokens: 8, total_tokens: 26 },
    });
    const { end_turn: _flag, ...response } = wire.result;
    return {
      ...wire,
      result: response,
      events: [
        ...wire.events.slice(0, -1),
        { type: "response.completed", response },
      ],
    };
  });
  // Sources checked 2026-12-18 · cx.events.terminal
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
  yield* profile("usage/unavailable", terminal, (mode) =>
    backend(requestBody(mode), [answer], proof, {
      usage: null,
      complete: { usage_metadata: { amount: null, metadata: null } },
    }),
  );
}

export const rate = {
  type: "codex.rate_limits",
  plan_type: "pro",
  metered_limit_name: "codex_example",
  limit_name: "Sample model",
  rate_limits: {
    primary: {
      used_percent: 74.62,
      window_minutes: 300,
      reset_at: 1_798_001_820,
    },
    secondary: {
      used_percent: 103.0,
      window_minutes: 10080,
      reset_at: 1_798_000_910,
    },
  },
  credits: { has_credits: true, unlimited: false, balance: "4.5600" },
};

function* limits(): Plan {
  for (const label of [
    "rate_limit_reached",
    "workspace_owner_credits_depleted",
    "workspace_member_credits_depleted",
    "workspace_owner_usage_limit_reached",
    "workspace_member_usage_limit_reached",
  ]) {
    const response = {
      ...received,
      "x-codex-rate-limit-reached-type": label,
      "x-codex-promo-message": "Sample offer",
    };
    // Sources checked 2026-12-18 · cx.events.windows cx.headers.reply
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/rate_limits.rs#L39-L223
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/protocol.rs#L2780-L2804
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
    yield* profile(
      "usage/limit-" + label,
      "cx.events.windows cx.headers.reply",
      (mode) =>
        backend(requestBody(mode), [answer], proof, { replyHeaders: response }),
    );
  }
  for (const [tag, details] of Object.entries({
    normal: rate,
    limited: {
      ...rate,
      rate_limits: { primary: null, secondary: rate.rate_limits.secondary },
    },
    unmetered: {
      ...rate,
      plan_type: "team",
      credits: { has_credits: true, unlimited: true, balance: null },
    },
    unknown: {
      type: rate.type,
      limit_name: null,
      metered_limit_name: null,
      credits: null,
      rate_limits: null,
    },
  })) {
    const old = { ...rate, limit_name: "Prior", metered_limit_name: "meter_b" };
    const info = {
      type: "codex.response.metadata",
      headers: { "X-Models-Etag": '"v3"', "x-openai-model": model },
    };
    const wire = backend(requestBody("ws"), [answer], proof, {
      before: [old, info, details],
      replyHeaders: received,
    });
    // Sources checked 2026-12-18 · cx.events.ws cx.events.windows
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/rate_limits.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/rate_limits.rs#L39-L223
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/protocol.rs#L2780-L2804
    yield dialogue(
      "codex/ws/meter-" + tag,
      socket + " cx.events.windows",
      "ws",
      codexTarget(model, "ws", "ws"),
      [pair("ws", wire)],
    );
  }
}

function* timing(): Plan {
  const cfg = {
    headers: {
      ...sessionHeaders,
      "x-responsesapi-include-timing-metrics": "true",
    },
  };
  const path = {
    scope: "response",
    num_engine_calls: 1,
    engine_iapi_total_ms: 930.25,
    sampling_and_stream_total_ms: 845.125,
  };
  const boundary = {
    version: 1,
    complete: true,
    boundary: "first_output_text_or_refusal",
    num_engine_calls: 1,
    engine_service_ttft_ms: 83.875,
    engine_service_sampling_ms: 32.625,
  };
  const both = { critical_path: path, pre_visible_inference: boundary };
  const event = (data: Obj, id = "resp_time") => ({
    type: "responsesapi.websocket_timing",
    timing_metrics: { response_id: id, ...data },
  });
  for (const [tag, after] of Object.entries({
    both: [event(both)],
    completed: [event({ critical_path: path })],
    boundary: [event({ pre_visible_inference: boundary })],
    end: [
      event({
        pre_visible_inference: { ...boundary, boundary: "response_end" },
      }),
    ],
    incomplete: [
      event({
        pre_visible_inference: {
          version: 1,
          complete: false,
          boundary: "response_end",
          num_engine_calls: 0,
        },
      }),
    ],
    wrongId: [event(both, "resp_other")],
    invalid: [event({ critical_path: { ...path, num_engine_calls: 2 } })],
    split: [
      event({ critical_path: path }),
      event({ pre_visible_inference: boundary }),
    ],
    repeated: [event(both), event(both)],
    newerVersion: [
      event({ pre_visible_inference: { ...boundary, version: 2 } }),
    ],
  })) {
    const wire = backend(requestBody("ws"), [answer], proof, {
      id: "resp_time",
      after,
    });
    // Sources checked 2026-12-18 · cx.events.ws
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/rate_limits.rs
    yield dialogue(
      "codex/ws/timing-" + tag,
      socket,
      "ws",
      codexTarget(model, "ws", "ws"),
      [pair("ws", wire, cfg)],
      "Retain native timing envelopes even when the CLI cannot attribute a duration from them.",
    );
  }
}

function* failures(): Plan {
  const out = outputMessage(["Partial", " text"], "msg_cx_incomplete", {
    status: "incomplete",
    phase: "commentary",
    [internal]: { turn_id: turnId, create_time: 1_798_000_120.375 },
  });
  const gate = live("Partial", "text");
  for (const reason of [
    "interrupted",
    "content_filter",
    "max_output_tokens",
    "reasoning_deadline_exceeded",
    "other",
  ]) {
    // Sources checked 2026-12-18 · cx.events.failure
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    yield* profile("failure/incomplete-" + reason, failed, (mode) =>
      backend(
        requestBody(mode),
        [
          outputMessage(["Prior result"], "msg_saved", {
            phase: "partial_answer",
          }),
          out,
        ],
        gate,
        {
          status: "incomplete",
          incomplete: reason,
          complete: { end_turn: false },
          usage: budget,
        },
      ),
    );
  }
  const cases = [
    "policy_capacity_unavailable",
    "server_is_overloaded",
    "slow_down",
    "rate_limit_exceeded",
    "context_length_exceeded",
    "insufficient_quota",
    "server_error",
    "invalid_prompt",
    "future_code",
  ];
  for (const code of cases) {
    const error = {
      code,
      message: "Could not finish. Try again in 1.25 seconds.",
      type: "server_error",
      headers: { "Retry-After": "8", "x-request-id": "req_example" },
    };
    // Sources checked 2026-12-18 · cx.events.failure
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    yield* profile("failure/response-" + code, failed, (mode) =>
      backend(requestBody(mode), [out], gate, {
        status: "failed",
        error,
        usage: budget,
        complete: { end_turn: false },
      }),
    );
  }
  yield* failuresFailureDelay();
  for (const code of ["policy_capacity_unavailable", "server_is_overloaded"]) {
    // Sources checked 2026-12-18 · cx.events.failure
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    yield* profile("failure/statusless-" + code, failed, (mode) => {
      const wire = backend(requestBody(mode), [out], gate);
      const terminal = {
        type: "error",
        error: {
          code,
          message: "Retry later.",
          headers: { "retry-after": "2" },
        },
        headers: { "retry-after": "8" },
      };
      return { ...wire, events: [...wire.events.slice(0, -1), terminal] };
    });
  }
  for (const mode of codexModes) {
    const wire = backend(requestBody(mode), [out], gate);
    const cutoff = wire.events.findIndex(
      (e) => e.type === "response.output_text.done",
    );
    // Sources checked 2026-12-18 · cx.events.failure live.failure
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    // https://developers.openai.com/api/docs/guides/error-codes
    // https://platform.claude.com/docs/en/build-with-claude/streaming
    yield dialogue(
      "codex/failure/abrupt-" + mode,
      failed + " live.failure",
      mode,
      codexTarget(model, mode, mode),
      [
        pair(mode, {
          ...wire,
          events: wire.events.slice(0, cutoff),
          disconnect: true,
        }),
      ],
    );
  }
}

function* failuresFailureDelay(): Plan {
  for (const retry of ["325 ms", "2s", "1.25 seconds"])
    // Sources checked 2026-12-18 · cx.events.failure
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    yield* profile("failure/delay-" + retry.split(" ")[0], failed, (mode) =>
      backend(
        requestBody(mode),
        [],
        { control: "no-output" },
        {
          status: "failed",
          error: {
            code: "rate_limit_exceeded",
            message: "Try again in " + retry + ".",
          },
          complete: { end_turn: false },
          usage: null,
        },
      ),
    );
}

export function* codexEvents(): Plan {
  yield* metadata();
  yield* increments();
  yield* accounting();
  yield* limits();
  yield* timing();
  yield* failures();
}
