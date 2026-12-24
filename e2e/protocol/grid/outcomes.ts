import {
  type Mode,
  type Obj,
  type Reply,
  live,
  signal,
  specimen,
  ws,
} from "../contract";
import {
  generationRequest,
  noUpstream,
  type Family,
  type Plan,
} from "../examples";
import { chat } from "../fixtures/chat";
import { claudeError, googleError, openaiError } from "../fixtures/errors";
import { gemini, generate } from "../fixtures/gemini";
import {
  type Block,
  messages,
  textBlock,
  thoughtBlock,
  wholeBlock,
} from "../fixtures/messages";
import {
  assistant,
  outputMessage,
  reasoningItem,
  refusal,
  responses,
} from "../fixtures/responses";
import { type Axis, label } from "../matrix";
import { distinct, optional, identifier, matches, oneOf } from "../match";
import {
  type Wires,
  envelope,
  grid,
  models,
  perFamily,
  prompt,
  textWires,
  channel,
} from "./profiles";

type Failure = "invalid" | "rate" | "capacity" | "quota";

const diagnostics = {
  invalid: "The input exceeds this model's context window.",
  rate: "Token rate limit reached. Retry in seven seconds.",
  capacity: "No available capacity for the selected model.",
  quota: "The project has exhausted its monthly quota.",
};

function rejection(
  family: Family,
  mode: Mode,
  kind: Failure,
  translated = false,
): Reply {
  const message = diagnostics[kind];
  const retry = kind === "rate" ? { "retry-after": "7" } : undefined;
  if (family === "messages") {
    const [status, type] = {
      invalid: [400, "invalid_request_error"],
      capacity: [529, "overloaded_error"],
      rate: [429, "rate_limit_error"],
      quota: [429, "rate_limit_error"],
    }[kind] as [number, string];
    const extra =
      kind === "quota"
        ? { details: { error_code: "enforced_spend_limit_reached" } }
        : {};
    const absentHeaders = kind === "quota" ? ["retry-after"] : [];
    if (!translated)
      return {
        ...claudeError(message, type, status, retry, extra),
        absentHeaders,
      };
    return {
      status,
      headers: retry,
      absentHeaders,
      body: {
        type: "error",
        error: { type, message, ...extra },
        request_id: optional(identifier("error request")),
      },
    };
  }
  if (family === "gemini") {
    const [code, status] = {
      invalid: [400, "INVALID_ARGUMENT"],
      capacity: [503, "UNAVAILABLE"],
      rate: [429, "RESOURCE_EXHAUSTED"],
      quota: [429, "RESOURCE_EXHAUSTED"],
    }[kind] as [number, string];
    const details =
      kind === "quota"
        ? [
            {
              "@type": "type.googleapis.com/google.rpc.QuotaFailure",
              violations: [
                {
                  ...(translated
                    ? {}
                    : {
                        subject: "projects/demo",
                        quotaId: "GenerateRequestsPerMonth",
                      }),
                  description: message,
                },
              ],
            },
          ]
        : undefined;
    return {
      ...googleError(message, status, code, details, retry),
      absentHeaders: kind === "quota" ? ["retry-after"] : [],
    };
  }
  const [status, type, code] = {
    invalid: [400, "invalid_request_error", "context_length_exceeded"],
    capacity: [503, "service_unavailable_error", "server_is_overloaded"],
    rate: [429, "rate_limit_error", "rate_limit_exceeded"],
    quota: [429, "insufficient_quota", "project_spend_limit_exceeded"],
  }[kind] as [number, string, string];
  return openaiError(mode, message, null, code, status, type, retry);
}

function filtering(a: Axis, model: string, empty = false): Wires {
  const inputs = prompt(model, "Use the policy fixture.");
  const pieces = empty ? [] : ["A safe", " preface."];
  const { id, created, message } = envelope(a);
  const gate = empty
    ? { control: "no-output" as const }
    : live(pieces[0], pieces[1]);
  const filtered = { type: "refusal", category: null, explanation: null };
  const google = empty
    ? {
        responseId: id,
        modelVersion: model,
        promptFeedback: { blockReason: "SAFETY" },
        usageMetadata: { promptTokenCount: 29, totalTokenCount: 29 },
      }
    : undefined;
  return {
    chat: chat(inputs.chat, pieces, {
      id,
      created,
      gate,
      finish: "content_filter",
      ...(empty
        ? {
            message: { role: "assistant", content: null, refusal: null },
            usage: {
              prompt_tokens: 29,
              completion_tokens: 0,
              total_tokens: 29,
            },
          }
        : {}),
    }),
    messages: messages(
      inputs.messages,
      empty ? [] : [textBlock(pieces)],
      gate,
      {
        id,
        stop: "refusal",
        complete: { stop_details: filtered },
        delta: { stop_details: filtered },
        ...(empty
          ? {
              usage: { input_tokens: 29, output_tokens: 0 },
              startUsage: { input_tokens: 29, output_tokens: 0 },
            }
          : {}),
      },
    ),
    responses: responses(
      inputs.responses,
      empty ? [] : [outputMessage(pieces, message, { status: "incomplete" })],
      gate,
      {
        id,
        created,
        status: "incomplete",
        incomplete: "content_filter",
        ...(empty
          ? {
              usage: {
                input_tokens: 29,
                output_tokens: 0,
                total_tokens: 29,
                input_tokens_details: {
                  cached_tokens: 0,
                  cache_write_tokens: 0,
                },
                output_tokens_details: { reasoning_tokens: 0 },
              },
            }
          : {}),
      },
    ),
    gemini: google
      ? { body: inputs.gemini, result: google, events: [google], gate }
      : generate(inputs.gemini, pieces, { id, finish: "SAFETY" }),
  };
}

function typedRefusal(a: Axis, model: string) {
  const inputs = prompt(model, "Return a sample refusal.");
  const pieces = ["I cannot", " help with this."];
  const { id, created, completed, message } = envelope(a);
  const wires = textWires(a, inputs, pieces);
  const gate = live(signal("I cannot", "refusal"), signal("help", "refusal"));
  wires.chat = chat(inputs.chat, pieces, {
    id,
    created,
    message: { role: "assistant", content: null, refusal: pieces.join("") },
    deltas: pieces.map((refusal) => ({ refusal })),
    gate,
  });
  wires.responses = responses(
    inputs.responses,
    [assistant(message, [refusal(pieces)])],
    gate,
    {
      id,
      created,
      completed,
    },
  );
  return wires;
}

function reasoningInputs(a: Axis, visible: boolean) {
  const model = {
    chat: "gpt-5.4",
    responses: "gpt-5.4",
    messages: "claude-opus-4-7",
    gemini: "gemini-4-hydrogen",
  }[a.up];
  const inputs = prompt(model, "Which departure arrives first?", 4096);
  inputs.chat.reasoning_effort = "high";
  inputs.responses.reasoning = {
    effort: "high",
    ...(visible ? { summary: "auto" } : {}),
  };
  inputs.messages.thinking = {
    type: "adaptive",
    display: visible ? "summarized" : "omitted",
  };
  inputs.messages.output_config = { effort: "high" };
  inputs.gemini.generationConfig = {
    maxOutputTokens: 4096,
    thinkingConfig: { thinkingLevel: "HIGH", includeThoughts: visible },
  };
  return inputs;
}

const hidden = "Y2lwaGVydGV4dC1uZXZlci1yZW5kZXI=";
const signature = "c2lnbmVkLXByb3ZpZGVyLTE=";

/** One upstream reasoning step: an optional public summary and the opaque blob it carries. */
interface Thought {
  summary?: string[];
  blob?: string;
}

/**
 * Claude `signature` and `redacted_thinking.data`, Gemini `thoughtSignature` and Responses
 * `encrypted_content` carry one opaque reasoning state of the upstream model. A wire protocol
 * is not a model verification domain. With reasoning envelopes disabled, pass each blob byte
 * for byte to the client's carrier so the client can replay it. Enabled `mz2.` envelopes
 * isolate models. Chat has no carrier. Gemini signs the answer Part, so its blob trails it.
 */
function upstreamThoughts(
  a: Axis,
  visible: boolean,
  summary: string[],
): { lead: Thought[]; trail: string[] } {
  // This upstream sends the public summary without a blob. Claude then needs an empty placeholder.
  const unsigned = visible && a.down === "messages" && a.up !== "messages";
  const blob = unsigned ? undefined : a.up === "responses" ? hidden : signature;
  if (a.up === "gemini")
    return { lead: visible ? [{ summary }] : [], trail: blob ? [blob] : [] };
  const lead = visible
    ? [{ summary, blob }]
    : a.up === "messages"
      ? [{ blob: hidden }, { blob: signature }]
      : a.up === "responses"
        ? [{ blob: hidden }]
        : [];
  return { lead, trail: [] };
}

/** A Claude client receives the exact blob, optionally behind the reversible `mz1.<item>.` id sigil. */
function claudeThought({ summary = [], blob }: Thought): Block {
  const block = thoughtBlock(summary, blob);
  if (blob === undefined) return block;
  const exact = blob.replace(/[$()*+.?[\\\]^{|}]/g, "\\$&");
  const sealed = matches("^(?:mz1\\.[A-Za-z0-9_:-]+\\.)?" + exact + "$");
  return {
    ...block,
    full: { ...block.full, signature: sealed },
    changes: block.changes.map((change) =>
      change.type === "signature_delta"
        ? { ...change, signature: sealed }
        : change,
    ),
  };
}

/**
 * `opens` is for a client whose provider announces a thought before its first words. An empty
 * thought tells it at once that the model is at work.
 */
function geminiThoughts(lead: Thought[], opens: boolean) {
  const parts = lead.map(({ summary, blob }) => ({
    ...(summary ? { thought: true, text: summary.join("") } : { text: "" }),
    ...(blob ? { thoughtSignature: blob } : {}),
  }));
  // A stream closes signed thoughts with an empty Part that holds the blob.
  const chunks = lead.flatMap(({ summary = [], blob }) => {
    const thoughts = summary.map((text) => [{ thought: true, text }]);
    const kind = summary.length ? { thought: true } : {};
    const start =
      opens && summary.length ? [[{ thought: true, text: "" }]] : [];
    return blob
      ? [...start, ...thoughts, [{ text: "", ...kind, thoughtSignature: blob }]]
      : [...start, ...thoughts];
  });
  return { parts, chunks };
}

function reasoning(a: Axis, visible: boolean): Wires {
  const inputs = reasoningInputs(a, visible);
  const { id, created, completed, message, thought } = envelope(a);
  const pieces = ["The north", " departure."];
  const summary = ["Compare", " both times."];
  const gate = visible
    ? live(signal("Compare", "reasoning"), signal("both", "reasoning"))
    : live("north", "departure");
  const { lead, trail } = upstreamThoughts(a, visible, summary);
  // Keep the native Claude fixture: redacted data plus an omitted, signed thinking block.
  const claudeLead =
    a.up !== "messages"
      ? lead.map(claudeThought)
      : visible
        ? [thoughtBlock(summary, signature)]
        : [
            wholeBlock({ type: "redacted_thinking", data: hidden }),
            thoughtBlock([""], signature),
          ];
  const steps: Thought[] = [...lead, ...trail.map((blob) => ({ blob }))];
  const items = steps.map((step, k) =>
    reasoningItem(
      k ? distinct("thought" + k, "items") : thought,
      step.summary ? [step.summary] : [],
      step.blob ? { encrypted_content: step.blob } : {},
    ),
  );
  const google = geminiThoughts(lead, a.down === "gemini" && a.up !== "gemini");
  const signed = trail.length ? { thoughtSignature: trail[0] } : {};
  const part = { text: pieces.join(""), ...signed };
  return {
    chat: chat(inputs.chat, pieces, {
      id,
      created,
      usage: {
        prompt_tokens: 54,
        completion_tokens: 30,
        total_tokens: 84,
        completion_tokens_details: { reasoning_tokens: 21 },
      },
    }),
    messages: messages(
      inputs.messages,
      [
        ...claudeLead,
        textBlock(pieces),
        ...trail.map((blob) => claudeThought({ blob })),
      ],
      gate,
      {
        id,
        usage: {
          input_tokens: 54,
          output_tokens: 30,
          output_tokens_details: { thinking_tokens: 21 },
        },
        startUsage: { input_tokens: 54, output_tokens: 1 },
        deltaUsage: {
          output_tokens: 30,
          output_tokens_details: { thinking_tokens: 21 },
        },
      },
    ),
    responses: responses(
      inputs.responses,
      [
        ...items.slice(0, lead.length),
        outputMessage(pieces, message),
        ...items.slice(lead.length),
      ],
      gate,
      {
        id,
        created,
        completed,
        common: { reasoning: inputs.responses.reasoning },
        usage: {
          input_tokens: 54,
          input_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
          output_tokens: 30,
          output_tokens_details: { reasoning_tokens: 21 },
          total_tokens: 84,
        },
      },
    ),
    gemini: gemini(
      inputs.gemini,
      [...google.parts, part],
      [
        ...google.chunks,
        [{ text: pieces[0] }],
        [{ text: pieces[1], ...signed }],
      ],
      gate,
      {
        id,
        usage: {
          promptTokenCount: 54,
          candidatesTokenCount: 9,
          thoughtsTokenCount: 21,
          totalTokenCount: 84,
        },
      },
    ),
  };
}

function incompatible(a: Axis, model: string) {
  const media: Record<Family, Obj> = {
    chat: { type: "file", file: { file_id: "file-localChatA" } },
    responses: { type: "input_file", file_id: "file-localResponseA" },
    messages: {
      type: "document",
      source: { type: "file", file_id: "file_01localClaude" },
    },
    gemini: {
      fileData: {
        mimeType: "application/pdf",
        fileUri: "gs://private-fixture/only.pdf",
      },
    },
  };
  const ref = media[a.down];
  const body = {
    chat: { model, messages: [{ role: "user", content: [ref] }] },
    responses: { model, input: [{ role: "user", content: [ref] }] },
    messages: {
      model,
      max_tokens: 512,
      messages: [{ role: "user", content: [ref] }],
    },
    gemini: { model, contents: [{ role: "user", parts: [ref] }] },
  }[a.down];
  const client = generationRequest(a.input, perFamily[a.down], { body });
  const message = matches(
    "(?:[Ff]ile|[Dd]ocument|[Uu][Rr][Ii]|[Mm]edia|文件|媒体)",
  );
  const detail = {
    type: "invalid_request_error",
    message,
    param: optional(oneOf(null, matches(".+"))),
    code: optional(
      oneOf(
        "unsupported_file_reference",
        "invalid_value",
        "unsupported_parameter",
        null,
      ),
    ),
  };
  const expected =
    a.down === "gemini"
      ? {
          status: 400,
          body: { error: { code: 400, status: "INVALID_ARGUMENT", message } },
        }
      : a.down === "messages"
        ? {
            status: 400,
            body: {
              type: "error",
              error: { type: "invalid_request_error", message },
              request_id: optional(identifier("reject")),
            },
          }
        : a.input === "ws"
          ? ws({ type: "error", status: 400, error: detail })
          : { status: 400, body: { error: detail } };
  return specimen(
    "grid/file-ownership/" + label(a),
    "grid.files",
    a.input,
    channel(a, model),
    noUpstream("reject", client, expected),
    "No configured shared file service. This local rejection is a suite convention.",
  );
}

export function* outcomeGrid(a: Axis): Plan {
  const model = models[a.up];
  if (a.up !== a.down && a.input !== "json") {
    const partial = textWires(a, prompt(model, "Continue the sailing list."), [
      "North pier",
      " via bay",
      " unavailable.",
    ]);
    const cut = { chat: 3, messages: 4, responses: 6, gemini: 2 };
    for (const family of [a.up, a.down]) {
      const sample = partial[family];
      partial[family] = {
        ...sample,
        events: sample.events.slice(0, cut[family]),
        disconnect: true,
      };
    }
    // Sources checked 2026-12-18 · live.failure
    // https://developers.openai.com/api/docs/guides/error-codes
    // https://platform.claude.com/docs/en/build-with-claude/streaming
    yield grid(a, "abort", "live.failure", partial, {
      note: "The provider disconnects after emitting real content. Propagate a transport interruption without a success event.",
    });
  }
  for (const key of ["invalid", "rate", "capacity", "quota"] as const) {
    const wires = textWires(a, prompt(model, "Use the failure fixture."), [
      "Not",
      " sent.",
    ]);
    // Sources checked 2026-12-18 · grid.errors
    // https://developers.openai.com/api/docs/guides/error-codes
    // https://platform.claude.com/docs/en/api/errors
    // https://aistudio.google.com/docs/api-errors?generate-content=true
    yield grid(a, "error-" + key, "grid.errors", wires, {
      offered: rejection(a.up, a.output, key),
      expected: rejection(a.down, a.input, key, a.down !== a.up),
      observation: { control: "rejected" },
      note: "Preserve the diagnostic and retry interval. Use the receiving API's status and native envelope.",
    });
  }
  // Sources checked 2026-12-18 · grid.refusal
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(
    a,
    "filtered-after-text",
    "grid.refusal",
    filtering(a, a.up === "messages" ? "claude-sonnet-5-5" : model),
  );
  if (a.up === "gemini")
    // Sources checked 2026-12-18 · grid.refusal
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://aistudio.google.com/api-reference/generate-content
    yield grid(a, "blocked-prompt", "grid.refusal", filtering(a, model, true));
  if ([a.up, a.down].every((v) => v === "chat" || v === "responses"))
    // Sources checked 2026-12-18 · grid.refusal
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://aistudio.google.com/api-reference/generate-content
    yield grid(a, "refusal-part", "grid.refusal", typedRefusal(a, model));
  yield* outcomeGridVariants(a);
  if ([a.down, a.up].every((f) => f === "chat" || f === "responses")) {
    const input = prompt(model, "Read the file.");
    input.chat.messages = [
      {
        role: "user",
        content: [
          { type: "text", text: "Read the file." },
          { type: "file", file: { file_id: "file-Shared91" } },
        ],
      },
    ];
    input.responses.input = [
      {
        role: "user",
        content: [
          { type: "input_text", text: "Read the file." },
          { type: "input_file", file_id: "file-Shared91" },
        ],
      },
    ];
    // Sources checked 2026-12-18 · grid.files
    // https://developers.openai.com/api/docs/guides/file-inputs
    // https://platform.claude.com/docs/en/api/messages/create
    // https://aistudio.google.com/api-reference/generate-content
    yield grid(
      a,
      "file-shared",
      "grid.files",
      textWires(a, input, ["North", " pier."]),
      {
        note: "This pair shares one OpenAI Files ownership domain.",
      },
    );
  }
  if (
    a.down !== a.up &&
    ![a.down, a.up].every((v) => v === "chat" || v === "responses")
  )
    // Sources checked 2026-12-18 · grid.files
    // https://developers.openai.com/api/docs/guides/file-inputs
    // https://platform.claude.com/docs/en/api/messages/create
    // https://aistudio.google.com/api-reference/generate-content
    yield incompatible(a, model);
}

function* outcomeGridVariants(a: Axis): Plan {
  // Sources checked 2026-12-18 · grid.reason
  // https://developers.openai.com/api/docs/guides/reasoning
  // https://platform.claude.com/docs/en/build-with-claude/thinking
  // https://aistudio.google.com/docs/thinking?generate-content=true
  yield grid(a, "private-thinking", "grid.reason", reasoning(a, false), {
    note: "Pass each opaque reasoning blob byte for byte to the client's carrier. Chat has no carrier.",
  });
  if (a.up !== "chat" && a.down !== "chat")
    // Sources checked 2026-12-18 · grid.reason
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://platform.claude.com/docs/en/build-with-claude/thinking
    // https://aistudio.google.com/docs/thinking?generate-content=true
    // https://platform.claude.com/docs/en/build-with-claude/streaming
    yield grid(a, "summary", "grid.reason", reasoning(a, true), {
      note:
        a.down === "messages" && a.up !== "messages"
          ? "The upstream sends this summary without an opaque blob. Use an empty signature placeholder. Require the first thinking increment before releasing the next."
          : "Pass the opaque reasoning blob byte for byte to the client's carrier.",
    });
}
