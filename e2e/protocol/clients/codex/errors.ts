import {
  check,
  close,
  closed,
  inspect,
  json,
  live,
  offer,
  ping,
  quiet,
  send,
  signal,
  specimen,
  stream,
  ws,
  type Headers,
  type Step,
} from "../../contract";
import { type Plan, dialogue, generationRequest, same } from "../../examples";
import { b64 } from "../../fixtures/media";
import { customItem, outputMessage } from "../../fixtures/responses";
import { exchange } from "../../output";
import { text, timed } from "../../responses/common";
import { interactive, notice } from "../../sockets/active";
import { held } from "../../sockets/common";
import { codexModes, codexPath, codexTarget, codexWS } from "../codex-target";
import {
  answer,
  api,
  backend,
  initial,
  model,
  pair,
  profile,
  proof,
  received,
  requestBody,
  sessionHeaders,
} from "./common";
import { additional, free, liteBody } from "./history";
import { socketTarget } from "./session";

const socket = "codex";
const closeTag = "cx.failure.close";
const errors = "cx.failure";
const interruptTag = "cx.interrupt";
const extensions = "cx.provider.errors";
const channel = {
  socket,
  headers: { ...sessionHeaders, ...codexWS },
  path: codexPath,
};
const responseId = "resp_active";
const command = {
  type: "response.interrupt",
  response_id: responseId,
  mode: "discard_partial_items",
};
const accepted = {
  type: "response.interrupt.accepted",
  response_id: responseId,
};

function* interruptions(): Plan {
  const body = liteBody("ws", [additional, ...initial]);
  for (const [label, controls] of Object.entries({
    early: { ack: accepted },
    late: {},
    drain: {},
    sequenced: { ack: { ...accepted, sequence_number: 5 } },
  })) {
    const wire = backend(
      body,
      [
        outputMessage(["Text", " in flight."], "msg_interrupted", {
          status: "incomplete",
        }),
      ],
      live("Text", "flight"),
      {
        id: responseId,
        status: "incomplete",
        incomplete: "interrupted",
        complete: { end_turn: false },
      },
    );
    const stage = interactive(
      "active",
      wire,
      channel,
      [{ body: command, ...controls }],
      { preserveNumbers: true },
    );
    const late = label === "late" ? notice("after", [accepted], channel) : [];
    const newRequest = timed(
      backend(
        liteBody("ws", [additional, ...initial], {
          timestamp: 1_798_000_125_000,
        }),
        [answer],
        proof,
        {
          id: "resp_next",
        },
      ),
      1,
    );
    // Sources checked 2026-12-18 · cx.interrupt
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs#L1127-L1225
    yield specimen(
      "codex/interrupt/" + label,
      interruptTag,
      "ws",
      socketTarget,
      [
        ...stage.steps,
        ...stage.finish,
        ...late,
        quiet("provider"),
        ...exchange("new", pair("ws", newRequest, { direct: true })),
      ],
      label === "drain"
        ? "Drain mode does not require a separate acknowledgment."
        : "Cancel accepts either order. Acknowledgment and terminal must both refer to the interrupted response.",
    );
  }
  yield* interruptionsRsPending(body);
}

function* interruptionsRsPending(body: { [x: string]: unknown }): Plan {
  const completedCall = customItem("ctc_finished", "call_finished", free.name, [
    "north,",
    "575",
  ]);
  const partial = { type: "reasoning", id: "rs_pending", summary: [] };
  for (const finished of [true, false]) {
    const wire = backend(
      body,
      [completedCall],
      live(signal("Check", "reasoning"), signal("board", "reasoning")),
      {
        id: responseId,
        status: "incomplete",
        incomplete: "interrupted",
        complete: {
          end_turn: false,
          output: [
            completedCall.full,
            ...(finished
              ? [{ ...partial, encrypted_content: "cipher_pending" }]
              : []),
          ],
        },
      },
    );
    const final = wire.events.pop()!;
    const item = { item_id: partial.id, output_index: 1 };
    wire.events.push(
      { type: "response.output_item.added", output_index: 1, item: partial },
      {
        type: "response.reasoning_text.delta",
        ...item,
        content_index: 0,
        delta: "Check",
      },
      {
        type: "response.reasoning_text.delta",
        ...item,
        content_index: 0,
        delta: " the board.",
      },
      finished
        ? {
            type: "response.output_item.done",
            output_index: 1,
            item: { ...partial, encrypted_content: "cipher_pending" },
          }
        : {
            type: "response.output_item.interrupted",
            response_id: responseId,
            ...item,
            sequence_number: 10,
          },
      { type: final.type, response: final.response },
    );
    const active = interactive(
      "stopping",
      wire,
      channel,
      [{ body: command, ack: accepted }],
      {
        preserveNumbers: true,
      },
    );
    // Sources checked 2026-12-18 · cx.interrupt cx.interrupt.item
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs#L1127-L1225
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/tests/suite/pending_input.rs#L1664-L1718
    yield specimen(
      "codex/interrupt/item-" + (finished ? "finished" : "interrupted"),
      interruptTag + " cx.interrupt.item",
      "ws",
      socketTarget,
      [...active.steps, ...active.finish],
    );
  }
  yield* interruptionsCodexInterrupt(body);
}

function* interruptionsCodexInterrupt(body: { [x: string]: unknown }): Plan {
  for (const [name, ack] of Object.entries({
    refused: { type: "response.interrupt.failed", response_id: responseId },
    priorId: { ...accepted, response_id: "resp_previous" },
  })) {
    const wire = backend(body, [answer], proof, { id: responseId });
    const control = interactive(
      "reject",
      wire,
      channel,
      [{ body: command, ack }],
      { preserveNumbers: true },
    );
    // Sources checked 2026-12-18 · cx.interrupt.error
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs#L1127-L1225
    yield specimen(
      "codex/interrupt/" + name,
      "cx.interrupt.error",
      "ws",
      socketTarget,
      [
        ...control.steps,
        ...control.finish,
        close("client", socket),
        closed("client", socket),
        ...exchange(
          "reopen",
          pair(
            "ws",
            timed(
              backend(
                liteBody("ws", [additional, ...initial], {
                  timestamp: 1_798_000_125_000,
                }),
                [answer],
                proof,
                { id: "resp_retry" },
              ),
              1,
            ),
            { direct: true, socket: "after-interrupt" },
          ),
        ),
      ],
      "A refused or mismatched acknowledgment retires the connection. Retry on a new socket.",
    );
  }
  const done = backend(body, [answer], proof, { id: responseId });
  const pending = interactive("noAck", done, channel, [{ body: command }], {
    preserveNumbers: true,
  });
  const subsequent = timed(
    backend(
      body,
      [outputMessage(["Later", " response."], "msg_second")],
      live("Later", "response."),
      {
        id: "resp_later",
        before: [{ ...accepted }],
      },
    ),
    1,
  );
  // Sources checked 2026-12-18 · cx.interrupt.error
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs#L1127-L1225
  yield specimen(
    "codex/interrupt/late-stale",
    "cx.interrupt.error",
    "ws",
    socketTarget,
    [
      ...pending.steps,
      ...pending.finish,
      ...exchange("later", pair("ws", subsequent, { direct: true })),
    ],
    "A stale control event is a wire-fidelity probe. It does not acknowledge the newer response.",
  );
}

function* wrappers(): Plan {
  const down = generationRequest("ws", api("ws"), { body: requestBody("ws") });
  const up = { ...down, path: codexPath };
  const retry = { "Retry-After": "21", "x-request-id": "req_top" };
  const inner = { "Retry-After": "3", "x-request-id": "req_nested" };
  const base = { type: "error" };
  const detail = {
    code: "rate_limit_exceeded",
    message: "Try again in 2s.",
    type: "rate_limit_error",
  };
  const examples = {
    status: {
      ...base,
      status: 429,
      error: { ...detail, headers: inner },
      headers: retry,
    },
    statusCode: { ...base, status_code: 429, error: detail, headers: retry },
    noStatus: {
      ...base,
      error: { code: "websocket_connection_limit_reached", headers: inner },
    },
    noParent: {
      ...base,
      error: { code: "previous_response_not_found", message: "No parent." },
    },
    malformedOptional: {
      ...base,
      status: 400,
      error: { ...detail, code: "invalid_value" },
      content_index: "unknown",
    },
    mixedHeaders: {
      ...base,
      status: 503,
      headers: { "retry-after": 3, "x-request-id": ["req_one", "req_two"] },
      error: { code: "server_is_overloaded", message: "Unavailable" },
    },
    credits: {
      ...base,
      status: 429,
      headers: {
        ...received,
        "x-codex-rate-limit-reached-type": "workspace_member_credits_depleted",
      },
      error: {
        type: "usage_limit_reached",
        message: "Budget limit.",
        plan_type: "pro",
        resets_at: 1_798_001_010,
      },
    },
  };
  for (const [name, event] of Object.entries(examples))
    // Sources checked 2026-12-18 · cx.failure cx.failure.close
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
    yield dialogue(
      "codex/ws/error-" + name,
      errors + " " + closeTag,
      "ws",
      socketTarget,
      [same(down, ws(event), { control: "rejected" }, up)],
    );
}

const terminalCodes: Record<string, number> = {
  insufficient_quota: 429,
  credit_balance_exhausted: 429,
  usage_not_included: 429,
  invalid_prompt: 400,
  misalignment_policy_violation: 400,
  api_key_spend_limit_exceeded: 429,
  project_spend_limit_exceeded: 429,
  organization_spend_limit_exceeded: 429,
  inference_hook_denied: 403,
  context_length_exceeded: 400,
  invalid_access_program: 400,
  unsupported_access_program: 400,
  content_policy_violation: 400,
  cyber_policy: 400,
  bio_policy: 400,
  access_program_not_enabled: 403,
  budget_reached: 400,
  audio_too_large: 400,
  audio_too_short: 400,
  invalid_audio: 400,
  invalid_audio_data: 400,
  invalid_audio_format: 400,
  missing_audio_sample_rate: 400,
  flex_unavailable: 429,
  model_not_found: 400,
};
function* provider(): Plan {
  for (const [code, status] of Object.entries(terminalCodes)) {
    const error = {
      code,
      type:
        code === "usage_not_included"
          ? code
          : status === 429
            ? "rate_limit_error"
            : "invalid_request_error",
      message: "Provider returned " + code,
      ...(code === "model_not_found"
        ? { subreason: "model_not_in_accessible_catalog" }
        : {}),
      ...(code === "misalignment_policy_violation"
        ? {
            misalignment: {
              error_type: "other",
              review_target: null,
              detailed_explanation: "Review the example.",
              steer: { message: "Confirm first." },
            },
          }
        : {}),
    };
    // Sources checked 2026-12-18 · cx.provider.errors
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/error.rs#L144-L246
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses_error.rs#L25-L119
    yield* profile(
      "provider/failed-" + code,
      extensions,
      (mode) =>
        backend(
          requestBody(mode),
          [],
          { control: "no-output" },
          {
            status: "failed",
            error,
            complete: { end_turn: false },
            usage: null,
          },
        ),
      {},
      "An isolated provider failure tests response parsing. It does not specify a client-side validation rule.",
    );
    for (const mode of codexModes) {
      const client = generationRequest(mode, api(mode), {
        body: requestBody(mode),
      });
      const headers: Headers = {
        "x-request-id": "req_policy",
        ...(status === 429 ? { "retry-after": "8" } : {}),
      };
      const offered =
        mode === "ws"
          ? ws({ type: "error", status, error: { ...error, headers } })
          : json({ error }, status, headers);
      // Sources checked 2026-12-18 · cx.provider.errors
      // Codex CLI 0.178.0 · OAuth client and wire types.
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/error.rs#L144-L246
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses_error.rs#L25-L119
      yield dialogue(
        "codex/provider/error-" + code + "/" + mode,
        extensions,
        mode,
        codexTarget(model, mode, mode),
        [
          same(
            client,
            offered,
            { control: "rejected" },
            { ...client, path: codexPath },
          ),
        ],
      );
    }
  }
}

function* closures(): Plan {
  const short = backend(requestBody("ws"), [answer], proof);
  for (const count of [0, 1]) {
    const client = generationRequest("ws", api("ws"), short);
    const reply = ws(...short.events.slice(0, count));
    // Sources checked 2026-12-18 · cx.failure.close cx.frame.kind
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs#L1178-L1326
    yield specimen(
      "codex/ws/1009-after-" + count,
      closeTag + " cx.frame.kind",
      "ws",
      socketTarget,
      [
        send("attempt", client),
        inspect("attempt", { ...client, path: codexPath }),
        offer("attempt", reply),
        close("provider", socket, 1009, "Message too large"),
        closed("client", socket, 1009),
        check("attempt", reply, "interrupted"),
        quiet("provider"),
      ],
      "Any received text frame changes the CLI's treatment of close 1009. A created event is not live model output.",
    );
  }
  const truncated = { ...short, events: short.events.slice(0, -1) };
  // Sources checked 2026-12-18 · cx.failure.close live.failure
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield specimen(
    "codex/ws/1009-after-delta",
    closeTag + " live.failure",
    "ws",
    socketTarget,
    [
      ...exchange("visible", pair("ws", truncated)),
      close("provider", socket, 1009, "Too large"),
      closed("client", socket, 1009),
      quiet("provider", undefined, undefined, 250),
    ],
  );
  const client = generationRequest("ws", api("ws"), short);
  const binary = stream("ws", [
    {
      binary: true,
      data: b64('{"type":"response.output_text.delta","delta":"opaque"}'),
    },
  ]);
  // Sources checked 2026-12-18 · cx.frame.kind
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs#L1178-L1326
  yield specimen(
    "codex/ws/binary",
    "cx.frame.kind",
    "ws",
    socketTarget,
    [
      ...exchange(
        "binary",
        same(
          client,
          binary,
          { control: "interrupted" },
          { ...client, path: codexPath },
        ),
      ),
      close("client", socket, 1003, "Binary event"),
      closed("client", socket),
      quiet("provider"),
    ],
    "Strict binary relay probe. JSON inside a binary packet cannot become a valid text event or unlock a gate.",
  );
}

function* fragments(): Plan {
  const size = 1 << 20;
  for (const length of [size - 1, size, size + 1, 2 * size + 5000]) {
    const placeholder = "INPUT_PLACEHOLDER";
    const body = requestBody("ws", {
      input: [
        initial[0],
        {
          type: "message",
          id: "msg_bytes",
          role: "user",
          content: [text(placeholder)],
        },
      ],
    });
    const frame = generationRequest("ws", api("ws"), { body });
    const sample = Buffer.from(JSON.stringify(frame.body));
    const beginning = sample.indexOf(placeholder);
    const budget = length - sample.length + placeholder.length;
    const leading = length > 2 * size ? size - beginning - 1 : 5;
    const payload =
      "a".repeat(leading) + "🚢" + "b".repeat(budget - leading - 4);
    const input = [
      initial[0],
      {
        type: "message",
        id: "msg_bytes",
        role: "user",
        content: [text(payload)],
      },
    ];
    const original = requestBody("ws", { input });
    const limit = length;
    const full = backend(original, [answer], proof, {
      replyHeaders: {
        ...received,
        "x-codex-websocket-max-message-bytes": String(limit),
      },
      fragment: true,
    });
    const envelope = pair("ws", full);
    envelope.client.fragments = [size, 2 * size].filter(
      (offset) => length > offset,
    );
    envelope.upstream.maxMessageBytes = limit;
    const active = held("payload", envelope);
    // Sources checked 2026-12-18 · cx.fragment cx.headers.reply
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses_websocket.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses.rs
    yield specimen(
      "codex/ws/fragment-" + length,
      "cx.fragment cx.headers.reply",
      "ws",
      socketTarget,
      [
        ...active.start,
        ping("provider", socket),
        ping("client", socket),
        ...active.finish,
      ],
      "One compact JSON message. The longest sample splits a four-byte character at the first 1 MiB fragment boundary.",
    );
  }
}

function* fallback(): Plan {
  const upgrade = generationRequest("ws", api("ws"), {
    body: requestBody("ws"),
  });
  const refusal = json(
    {
      error: {
        type: "invalid_request_error",
        message: "Upgrade required.",
        code: null,
      },
    },
    426,
    { "x-request-id": "req_rejected_upgrade" },
  );
  const reject: Step = {
    op: "reject-upgrade",
    key: "upgrade",
    request: { ...upgrade, path: codexPath },
    reply: refusal,
  };
  const first = pair("sse", backend(requestBody("sse")));
  // Sources checked 2026-12-18 · cx.fallback.http
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L2112-L2210
  yield specimen(
    "codex/ws/426-client",
    "cx.fallback.http",
    "ws",
    socketTarget,
    [
      reject,
      send("socket", upgrade),
      check("socket", refusal, "rejected"),
      quiet("provider"),
      ...exchange("plain", first),
    ],
    "A transparent transport forwards the handshake refusal. The client then reissues the request once as SSE.",
  );
  // Sources checked 2026-12-18 · cx.fallback.http
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L2112-L2210
  yield specimen(
    "codex/ws/426-provider",
    "cx.fallback.http",
    "ws",
    codexTarget(model, "sse", "ws"),
    [reject, ...exchange("http", first), quiet("provider")],
    "A socket-preferring provider rejects the upgrade before any create frame. Use HTTP for the original streaming caller.",
  );
}

export function* codexFailures(): Plan {
  yield* interruptions();
  yield* wrappers();
  yield* provider();
  yield* closures();
  yield* fragments();
  yield* fallback();
  yield* limits();
}

function* limits(): Plan {
  const names = [
    "rate_limit_reached",
    "workspace_owner_credits_depleted",
    "workspace_member_credits_depleted",
    "workspace_owner_usage_limit_reached",
    "workspace_member_usage_limit_reached",
  ];
  const records: [number, string, string][] = [
    ...names.map((reason): [number, string, string] => [
      429,
      "usage_limit_reached",
      reason,
    ]),
    [429, "spend_limit_reached", "workspace_member_usage_limit_reached"],
    [429, "organization_usage_limit_exceeded", ""],
    [429, "route_rate_limit_exceeded", ""],
    [503, "policy_capacity_unavailable", ""],
    [503, "server_is_overloaded", ""],
    [503, "slow_down", ""],
    [403, "invalid_workspace_selected", ""],
    [403, "codex_workspace_access_denied", ""],
    [403, "request_authorization_denied", ""],
    [403, "model_not_found", ""],
    [404, "model_not_found", ""],
  ];
  for (const [status, code, reason] of records)
    for (const mode of codexModes) {
      const headers: Headers = {
        ...received,
        "retry-after": "15",
        ...(reason ? { "x-codex-rate-limit-reached-type": reason } : {}),
      };
      const error = {
        code,
        message: "Provider diagnostic " + code,
        type: reason
          ? "usage_limit_reached"
          : status === 429
            ? "rate_limit_error"
            : "server_error",
        ...(reason
          ? {
              plan_type: "pro",
              limit_window_minutes: 300,
              resets_at: 1_798_000_420,
            }
          : {}),
      };
      const client = generationRequest(mode, api(mode), {
        body: requestBody(mode),
      });
      const reply =
        mode === "sse"
          ? json({ error }, status, headers)
          : ws({ type: "error", status, error, headers });
      // Sources checked 2026-12-18 · cx.provider.errors cx.events.windows
      // Codex CLI 0.178.0 · OAuth client and wire types.
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/error.rs#L144-L246
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/sse/responses_error.rs#L25-L119
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/rate_limits.rs#L39-L223
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/protocol.rs#L2780-L2804
      yield dialogue(
        "codex/provider/" +
          [code, status, reason || "ordinary", mode].join("/"),
        extensions + " cx.events.windows",
        mode,
        codexTarget(model, mode, mode),
        [
          same(
            client,
            reply,
            { control: "rejected" },
            { ...client, path: codexPath },
          ),
        ],
      );
    }
}
