import { live, signal, type Obj } from "../contract";
import {
  type Generation,
  type Plan,
  nativeGeneration,
  responsesTarget,
  variants,
} from "../examples";
import { rejected } from "../fixtures/failure";
import { pcm } from "../fixtures/media";
import {
  astra,
  assistant,
  itemEvents,
  numbered,
  outputMessage,
  outputText,
  refusal,
  respond,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import {
  ask,
  basic,
  exampleParts,
  incremental,
  invalid,
  proof,
  sample,
  simple,
} from "./common";

const model = "omni-moderation-latest";
const score = { mode: "score" };
const block = { mode: "block" };
const atLimit = {
  input_tokens: 89,
  input_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
  output_tokens: 16,
  output_tokens_details: { reasoning_tokens: 12 },
  total_tokens: 105,
};
const failed = {
  type: "error",
  code: "server_error",
  message: "One classification failed.",
};
const allow = {
  model,
  type: "moderation_result",
  flagged: false,
  categories: {
    harassment: false,
    "harassment/threatening": false,
    violence: false,
  },
  category_scores: {
    harassment: 0.0000319,
    "harassment/threatening": 1.8e-7,
    violence: 0.0000034,
  },
  category_applied_input_types: {
    harassment: ["text"],
    "harassment/threatening": ["text"],
    violence: ["text"],
  },
};
const flagged = {
  ...allow,
  flagged: true,
  categories: { ...allow.categories, harassment: true },
  category_scores: { ...allow.category_scores, harassment: 0.987 },
};

function* moderation(): Plan {
  const settings = {
    default: { model },
    score: { model, policy: { input: score, output: score } },
    null: { model, policy: null },
    mixed: { model, policy: { input: null, output: score } },
    input: { model, policy: { input: block } },
    output: { model, policy: { output: block } },
  };
  for (const [name, moderation] of Object.entries(settings)) {
    // Sources checked 2026-12-18 · resp.moderation
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* simple(
      "moderation/" + name,
      "resp.moderation",
      ask({ moderation }),
      {
        complete: { moderation: { input: allow, output: allow } },
        start: { moderation: null },
      },
    );
  }
  for (const [tag, input, output] of [
    ["input-error", failed, allow],
    ["output-error", allow, failed],
    ["error", failed, failed],
    ["flagged-input", flagged, allow],
    ["flagged-output", allow, flagged],
  ] as const) {
    // Sources checked 2026-12-18 · resp.moderation
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* simple(
      "moderation/" + tag,
      "resp.moderation",
      ask({ moderation: settings.score }),
      {
        complete: { moderation: { input, output } },
      },
    );
  }
  const denied = assistant("msg_safety", [
    outputText(["I checked", " the index."]),
    refusal(["No ", "details."]),
  ]);
  // Sources checked 2026-12-18 · resp.moderation
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample(
    "moderation/decline",
    "resp.moderation",
    responses(
      ask({ moderation: settings.score }),
      [denied],
      live("checked", signal("details", "refusal")),
      {
        complete: { moderation: { input: flagged, output: allow } },
      },
    ),
  );
  // Sources checked 2026-12-18 · resp.moderation resp.incomplete
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample(
    "moderation/filtered",
    "resp.moderation resp.incomplete",
    responses(
      ask({ moderation: settings.output }),
      [outputMessage(exampleParts, "msg_cutoff", { status: "incomplete" })],
      proof,
      {
        status: "incomplete",
        incomplete: "content_filter",
        complete: { moderation: { input: allow, output: flagged } },
      },
    ),
  );
  // Sources checked 2026-12-18 · resp.moderation
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* invalid(
    "moderation/dedicated-model",
    "resp.moderation",
    ask({ moderation: { model: "omni-moderation-csam-latest" } }),
    "moderation.model",
    "Unsupported inline model.",
  );
}

function* failures(): Plan {
  for (const reason of [
    "max_output_tokens",
    "max_messages",
    "content_filter",
  ]) {
    const body = ask(
      reason === "max_output_tokens" ? { max_output_tokens: 16 } : {},
    );
    const wire = responses(
      body,
      [
        outputMessage(["A partial", " answer"], "msg_cut", {
          status: "incomplete",
        }),
      ],
      live("partial", "answer"),
      { status: "incomplete", incomplete: reason, usage: atLimit },
    );
    // Sources checked 2026-12-18 · resp.incomplete
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample("incomplete/" + reason, "resp.incomplete", wire);
  }
  const filtered = responses(
    ask({ max_output_tokens: 16 }),
    [],
    { control: "no-output" },
    {
      status: "incomplete",
      incomplete: "max_output_tokens",
      usage: {
        input_tokens: 217,
        input_tokens_details: { cache_write_tokens: 0, cached_tokens: 0 },
        output_tokens: 16,
        output_tokens_details: { reasoning_tokens: 16 },
        total_tokens: 233,
      },
    },
  );
  // Sources checked 2026-12-18 · resp.incomplete resp.usage
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample(
    "incomplete/reasoning-only",
    "resp.incomplete resp.usage",
    filtered,
  );
  for (const [status, type, code] of [
    [400, "invalid_request_error", "context_length_exceeded"],
    [403, "permission_error", "access_denied"],
    [400, "invalid_request_error", "previous_response_not_found"],
    [409, "conflict_error", "conflict"],
    [422, "unprocessable_entity_error", "unprocessable"],
    [429, "rate_limit_error", "rate_limit_exceeded"],
    [429, "insufficient_quota", "insufficient_quota"],
    [500, "server_error", "server_error"],
    [503, "server_error", "overloaded"],
  ] as const) {
    const lost = code === "previous_response_not_found";
    const body = ask(
      lost ? { previous_response_id: "resp_gone" } : { truncation: "disabled" },
    );
    // Sources checked 2026-12-18 · resp.errors
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield* rejected(
      "responses/request-error/" + code,
      "resp.errors",
      responsesAPI,
      body,
      {
        status,
        type,
        code,
        message: "Synthetic request error " + code,
        param: lost ? "previous_response_id" : null,
        headers: {
          "x-request-id": "req_origin_4",
          ...(status === 429
            ? { "retry-after": "2", "x-ratelimit-reset-tokens": "1842ms" }
            : {}),
        },
      },
    );
  }
  yield* failuresFailed();
}

function* failuresFailed(): Plan {
  const errors = [
    "server_error",
    "rate_limit_exceeded",
    "invalid_prompt",
    "data_residency_mismatch",
    "bio_policy",
    "vector_store_timeout",
    "invalid_image",
    "invalid_image_format",
    "invalid_base64_image",
    "invalid_image_url",
    "image_too_large",
    "image_too_small",
    "image_parse_error",
    "image_content_policy_violation",
    "invalid_image_mode",
    "image_file_too_large",
    "unsupported_image_media_type",
    "empty_image_file",
    "failed_to_download_image",
    "image_file_not_found",
  ];
  for (const code of errors) {
    const picture = code.includes("image");
    const path = picture ? "input[0].content[1]" : null;
    const body = picture
      ? ask({
          input: [
            {
              role: "user",
              content: [
                {
                  type: "input_text",
                  text: "Describe the unavailable sample.",
                },
                {
                  type: "input_image",
                  detail: "auto",
                  file_id: "file-unavailable",
                },
              ],
            },
          ],
        })
      : code === "vector_store_timeout"
        ? ask({
            tools: [{ type: "file_search", vector_store_ids: ["vs_delay"] }],
          })
        : ask();
    const error = {
      code,
      message: "Provider failure " + code,
      param: path,
      type: "server_error",
    };
    // Sources checked 2026-12-18 · resp.errors
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield* sample(
      "failed/" + code,
      "resp.errors",
      responses(
        body,
        [],
        { control: "no-output" },
        { error, status: "failed", usage: null },
      ),
      responsesAPI,
      "This checks a provider-supplied failure. It does not predict how a file will fail validation.",
    );
  }
  const labels = [
    "potentially_unintended_data_access",
    "potentially_unintended_data_transfer",
    "potentially_unintended_destructive_activity",
    "other",
    "future_provider_type",
  ];
  for (const [index, error_type] of labels.entries()) {
    const misalignment = {
      error_type,
      detailed_explanation: "Check the supplied example.",
      review_target: index % 2 ? null : "msg_example",
      steer: { message: "Review the sample first." },
    };
    const error = {
      code: "misalignment_policy_violation",
      message: "Manual review needed.",
      misalignment,
    };
    // Sources checked 2026-12-18 · resp.errors
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield* sample(
      "misalignment/" + error_type,
      "resp.errors",
      responses(
        ask(),
        [],
        { control: "no-output" },
        { error, status: "failed", usage: null },
      ),
    );
  }
}

function* terminal(): Plan {
  const partial = outputMessage(["Already", " received."], "msg_partial", {
    status: "incomplete",
  });
  const gate = live("Already", "received");
  const wire = responses(ask(), [partial], gate, {
    status: "failed",
    error: { code: "server_error", message: "Lost contact.", param: null },
  });
  // Sources checked 2026-12-18 · resp.errors
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* sample("partial-failure", "resp.errors", wire);
  const queued = {
    ...wire.result,
    status: "queued",
    error: null,
    output: [],
    usage: null,
  };
  // Sources checked 2026-12-18 · resp.stream.terminal live.failure
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield* incremental(
    "failure-after-text",
    "resp.stream.terminal live.failure",
    {
      ...wire,
      events: numbered([
        { type: "response.created", response: queued },
        { type: "response.queued", response: queued },
        ...wire.events.slice(1),
      ]),
    },
    "The server can send a queue event. Keep its sequence position.",
  );
  const limited = responses(ask({ max_output_tokens: 16 }), [partial], gate, {
    status: "incomplete",
    incomplete: "max_output_tokens",
    usage: atLimit,
  });
  // Sources checked 2026-12-18 · resp.stream.terminal
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental("incomplete-after-text", "resp.stream.terminal", limited);
  const events = wire.events.slice(
    0,
    wire.events.findIndex((e) => e.type === "response.output_text.done") + 1,
  );
  yield* terminalTextDone(wire, events);
  for (const [name, fields] of Object.entries({
    absent: {},
    nullable: { output: null },
  })) {
    const generated = respond(ask(), exampleParts);
    const { output: _output, ...rest } = generated.result;
    // Sources checked 2026-12-18 · resp.stream.terminal
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield* incremental(
      "terminal/" + name,
      "resp.stream.terminal",
      {
        ...generated,
        events: generated.events.map((event) =>
          event.type === "response.completed"
            ? { ...event, response: { ...rest, ...fields } }
            : event,
        ),
      },
      "Compatibility shape accepted by the SDK. Native transport preserves the server snapshot verbatim.",
    );
  }
  const sounded = pcm(24000, 1200, 360);
  const second = pcm(24000, 1200, 440);
  const audio = respond(basic(), ["Sound", " sample"], {
    before: [
      { type: "response.audio.delta", delta: sounded },
      { type: "response.audio.transcript.delta", delta: "Sound" },
      { type: "response.audio.delta", delta: second },
      { type: "response.audio.done" },
      { type: "response.audio.transcript.delta", delta: " sample" },
      { type: "response.audio.transcript.done" },
    ],
  });
  // Sources checked 2026-12-18 · resp.stream.calls
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental(
    "audio-events",
    "resp.stream.calls",
    {
      ...audio,
      gate: live(signal(sounded, "audio"), signal(second, "audio")),
    },
    "These are documented server events. No request parameter for audio generation is assumed.",
  );
  const padded = respond(ask(), ["", "  ", "出发", "返程"], { fragment: true });
  // Sources checked 2026-12-18 · resp.stream.lifecycle live.gate live.content
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://html.spec.whatwg.org/multipage/server-sent-events.html
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://aistudio.google.com/api-reference/generate-content
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield* incremental(
    "empty-then-content",
    "resp.stream.lifecycle live.gate live.content",
    {
      ...padded,
      gate: live("出发", "返程"),
      events: padded.events.map((event) =>
        event.delta === "" ? { ...event, obfuscation: "出发" } : event,
      ),
    },
  );
}

function* terminalTextDone(wire: Generation, events: Obj[]): Plan {
  // Sources checked 2026-12-18 · resp.stream.terminal live.failure
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield* incremental(
    "disconnect-before-text-done",
    "resp.stream.terminal live.failure",
    {
      ...wire,
      events: events.slice(0, -1),
      disconnect: true,
    },
  );
  // Sources checked 2026-12-18 · resp.stream.terminal live.failure
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield* variants(
    "responses/terminal/eof",
    "resp.stream.terminal live.failure",
    ["sse"] as const,
    responsesTarget(astra, "sse"),
    (mode) => nativeGeneration(mode, responsesAPI, { ...wire, events }),
    "The HTTP body ends cleanly without a Responses terminal event. Do not manufacture completion.",
  );
  // Sources checked 2026-12-18 · resp.stream.terminal live.failure
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield* incremental(
    "disconnect-after-text-done",
    "resp.stream.terminal live.failure",
    {
      ...wire,
      events,
      disconnect: true,
    },
    "A text boundary does not complete the response. The provider closes before item.done.",
  );
  // Sources checked 2026-12-18 · resp.stream.terminal live.failure
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield* incremental(
    "disconnect-after-item",
    "resp.stream.terminal live.failure",
    {
      ...wire,
      events: wire.events.slice(0, -1),
      disconnect: true,
    },
  );
  // Sources checked 2026-12-18 · resp.stream.terminal live.failure
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield* variants(
    "responses/terminal/transport-error",
    "resp.stream.terminal live.failure",
    ["sse", "ws"] as const,
    (mode) => responsesTarget(astra, mode),
    (mode) => {
      const detail = {
        code: "server_error",
        param: null,
        message: "Stop before the end.",
      };
      const error: Obj =
        mode === "sse"
          ? { type: "error", ...detail }
          : {
              type: "error",
              error: {
                ...detail,
                type: "server_error",
                headers: { "retry-after": "2" },
              },
              status: 500,
            };
      return nativeGeneration(mode, responsesAPI, {
        ...wire,
        events: numbered([...events.slice(0, -1), error]),
      });
    },
  );
  const ordinary = outputMessage(["Same", " one"], "msg_parallel_1", {
    phase: "commentary",
  });
  const duplicate = outputMessage(["Same", " two"], "msg_parallel_2", {
    phase: "final_answer",
  });
  const disordered = responses(
    ask(),
    [ordinary, duplicate],
    live(signal("Same", "text", 1), signal("one", "text", 0)),
  );
  const a = itemEvents(ordinary, 0);
  const b = itemEvents(duplicate, 1);
  // Sources checked 2026-12-18 · resp.stream.lifecycle
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental("interleaved-messages", "resp.stream.lifecycle", {
    ...disordered,
    events: numbered([
      ...disordered.events.slice(0, 2),
      ...a.slice(0, 3),
      ...b,
      ...a.slice(3),
      disordered.events.at(-1)!,
    ]),
  });
}

export function* responseErrors(): Plan {
  yield* moderation();
  yield* failures();
  yield* terminal();
}
