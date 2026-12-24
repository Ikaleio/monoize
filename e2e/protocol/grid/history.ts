import { type Obj, type Request, type Reply, specimen, ws } from "../contract";
import { generationRequest, noUpstream, type Plan } from "../examples";
import { api as codex, requestBody, reference } from "../clients/codex/common";
import { clientSnapshot } from "../clients/codex/headers";
import { persistentTurn } from "../clients/codex/reasoning";
import { currentVersion, messagesAPI } from "../fixtures/messages";
import { mp3, pdf, pdfURI, png, pngURI, uri } from "../fixtures/media";
import { astra } from "../fixtures/responses";
import {
  distinct,
  identifier,
  jsonString,
  matches,
  oneOf,
  optional,
} from "../match";
import { label, type Axis } from "../matrix";
import { clockSettings } from "../responses/persistent";
import {
  channel,
  grid,
  models,
  perFamily,
  prompt,
  textWires,
  type Inputs,
} from "./profiles";

const flights = ["North pier", " at 09:35."];
const name = "timetable";
const description = "Read one pier's timetable.";
const parameters = {
  type: "object",
  properties: { pier: { type: "string" } },
  required: ["pier"],
  additionalProperties: false,
};
const declaration = { name, description };
const first = "Read the sailing boards.";
const later = "Which departure is earlier?";
const requestId = "call_east";
const otherId = "call_west";
const board = png(5, 512);
const error = "West service unavailable.";
const west = { pier: "West" };
const east = { pier: "East" };
const txt = (text: string) => ({ type: "text", text });
const photo = {
  type: "image",
  source: { type: "base64", media_type: "image/png", data: board },
};
const document = {
  type: "document",
  title: "pier.pdf",
  source: { type: "base64", media_type: "application/pdf", data: pdf },
};
const signed = "cHJpdmF0ZS1zaWduYXR1cmUtR29vZ2xl";
const migrated = "skip_thought_signature_validator";
const googleModel = "gemini-3.8-flash";
const modelFor = (a: Axis) =>
  a.up === "gemini"
    ? googleModel
    : a.up === "messages"
      ? "claude-opus-4-7"
      : a.up === "responses"
        ? astra
        : models[a.up];

function input(model: string): Inputs {
  const base = prompt(model, first);
  return {
    chat: {
      ...base.chat,
      tools: [
        {
          type: "function",
          function: { ...declaration, parameters, strict: false },
        },
      ],
    },
    responses: {
      ...base.responses,
      tools: [{ type: "function", ...declaration, parameters, strict: false }],
    },
    messages: {
      ...base.messages,
      tools: [{ ...declaration, input_schema: parameters, strict: false }],
    },
    gemini: {
      ...base.gemini,
      tools: [
        {
          functionDeclarations: [
            { ...declaration, parametersJsonSchema: parameters },
          ],
        },
      ],
    },
  };
}

const noValue = optional(oneOf(null, matches(".+")));
/** An error of the gateway about the request, in the protocol of the client. */
export function refusal(a: Axis, hint: string): Reply {
  const message = matches(hint);
  const detail = {
    type: "invalid_request_error",
    message,
    param: noValue,
    code: noValue,
  };
  return a.down === "messages"
    ? {
        status: 400,
        body: {
          type: "error",
          error: { type: "invalid_request_error", message },
          request_id: optional(identifier("error")),
        },
      }
    : a.down === "gemini"
      ? {
          status: 400,
          body: { error: { code: 400, message, status: "INVALID_ARGUMENT" } },
        }
      : a.input === "ws"
        ? ws({ type: "error", status: 400, error: detail })
        : { status: 400, body: { error: detail } };
}

export function deny(
  a: Axis,
  scenario: string,
  tags: string,
  client: Request,
  hint: string,
  model: string,
  note: string,
) {
  return specimen(
    "grid/" + scenario + "/" + label(a),
    tags,
    a.input,
    channel(a, model),
    noUpstream("deny", client, refusal(a, hint)),
    note,
  );
}

function* nested(a: Axis): Plan {
  if (a.down === "chat") return;
  const model = modelFor(a);
  const errorFlag = a.down !== "responses";
  for (const kind of ["image", "pdf", "audio"] as const) {
    if (kind === "audio" && a.down === "messages") continue;
    const data = nestedDataSetup(a, model, errorFlag, kind);
    if (a.up === "chat" || (a.up === "messages" && kind === "audio")) {
      const wire = generationRequest(a.input, perFamily[a.down], {
        body: data[a.down],
      });
      // Sources checked 2026-12-18 · grid.nested
      // https://platform.claude.com/docs/en/api/messages/create
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      // https://aistudio.google.com/docs/function-calling?generate-content=true
      yield deny(
        a,
        "nested-unavailable-" + kind,
        "grid.nested",
        wire,
        "(?:[Tt]ool|[Ff]unction|[Aa]udio|[Ii]mage|[Dd]ocument|[Mm]edia|工具|媒体)",
        model,
        "The target cannot attach this media type to tool output. A new user attachment would change its owner.",
      );
      continue;
    }
    // Sources checked 2026-12-18 · grid.nested
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    yield grid(
      a,
      "nested-" + kind,
      "grid.nested",
      textWires(a, data, flights),
      {
        note: "Bind the media to the east call. Keep the west error separate. Use Google's documented placeholder only on imported history.",
      },
    );
  }
}

function nestedDataSetup(
  a: Axis,
  model: string,
  errorFlag: boolean,
  kind: "image" | "pdf" | "audio",
) {
  const data = input(model);
  const media =
    kind === "image"
      ? { type: "input_image", detail: "auto", image_url: pngURI(board) }
      : kind === "pdf"
        ? { type: "input_file", filename: "pier.pdf", file_data: pdfURI }
        : { type: "input_audio", audio_url: uri("audio/mpeg", mp3) };
  const refName =
    a.down === "gemini" || kind === "pdf"
      ? kind === "image"
        ? "pier.png"
        : kind === "pdf"
          ? "pier.pdf"
          : "pier.mp3"
      : identifier("nested-media", "^[A-Za-z0-9_.-]+$");
  const part =
    kind === "image"
      ? { mimeType: "image/png", displayName: refName, data: board }
      : kind === "pdf"
        ? { mimeType: "application/pdf", displayName: refName, data: pdf }
        : { mimeType: "audio/mpeg", displayName: refName, data: mp3 };
  const signature = a.down === "gemini" ? signed : migrated;
  const toolResult = {
    type: "tool_result",
    tool_use_id: requestId,
    content: [txt("Timetable."), kind === "image" ? photo : document],
  };
  const firstCall =
    a.down === "responses" ? '{"pier":"East"}' : jsonString(east);
  const secondCall =
    a.down === "responses" ? '{"pier":"West"}' : jsonString(west);
  data.responses.input = [
    { role: "user", content: first },
    { type: "function_call", name, call_id: requestId, arguments: firstCall },
    { type: "function_call", name, call_id: otherId, arguments: secondCall },
    {
      type: "function_call_output",
      call_id: requestId,
      output: [{ type: "input_text", text: "Timetable." }, media],
    },
    {
      type: "function_call_output",
      call_id: otherId,
      output: errorFlag ? jsonString({ error }) : error,
    },
    { role: "user", content: later },
  ];
  data.messages.messages = [
    { role: "user", content: first },
    {
      role: "assistant",
      content: [
        { type: "tool_use", id: requestId, name, input: east },
        { type: "tool_use", id: otherId, name, input: west },
      ],
    },
    {
      role: "user",
      content: [
        toolResult,
        {
          type: "tool_result",
          tool_use_id: otherId,
          content: error,
          ...(errorFlag ? { is_error: true } : {}),
        },
        txt(later),
      ],
    },
  ];
  data.gemini.contents = [
    { role: "user", parts: [{ text: first }] },
    {
      role: "model",
      parts: [
        {
          functionCall: { id: requestId, name, args: east },
          thoughtSignature: signature,
        },
        { functionCall: { id: otherId, name, args: west } },
      ],
    },
    {
      role: "user",
      parts: [
        {
          functionResponse: {
            id: requestId,
            name,
            response: {
              output: "Timetable.",
              attachment: { $ref: part.displayName },
            },
            parts: [{ inlineData: part }],
          },
        },
        {
          functionResponse: {
            id: otherId,
            name,
            response: errorFlag ? { error } : { output: error },
          },
        },
        { text: later },
      ],
    },
  ];
  return data;
}

const steps = [
  ["East", "West"],
  ["North", "South"],
];
const signatureB = "c2Vjb25kLWdvb2dsZS1zdGVw";
// Each client step replays one opaque reasoning blob. Encrypted content, thinking signatures and
// redacted data carry the same state: the wire protocol is not the model verification domain.
const blobs: Partial<Record<Axis["down"], string[]>> = {
  messages: ["cHJpdmF0ZS1jbGF1ZGUtc2lnbmF0dXJl", "c2Vjb25kLWNsYXVkZS1zdGVw"],
  responses: [
    "cHJpdmF0ZS1lbmNyeXB0ZWQtY29udGVudA==",
    "ZW5jcnlwdGVkLXNlY29uZC1zdGVw",
  ],
};
function* history(a: Axis): Plan {
  const model = modelFor(a);
  const data = input(model);
  const chat: Obj[] = [{ role: "user", content: first }];
  const messages: Obj[] = [{ role: "user", content: first }];
  const responses: Obj[] = [{ role: "user", content: first }];
  const gemini: Obj[] = [{ role: "user", parts: [{ text: first }] }];
  for (const [i, piers] of steps.entries()) {
    const ids = piers.map((pier) => "call_" + pier);
    const values = piers.map((_, j) => ({
      eta: ["09:35", "10:40", "07:15", "08:25"][i * 2 + j],
    }));
    const args = piers.map((pier) => ({ pier }));
    const strings = args.map((arg) =>
      a.down === "chat" || a.down === "responses"
        ? JSON.stringify(arg)
        : jsonString(arg),
    );
    const results = values.map((value) =>
      a.down === "gemini" ? jsonString(value) : JSON.stringify(value),
    );
    const calls = ids.map((id, j) => ({
      type: "function",
      id,
      function: { name, arguments: strings[j] },
    }));
    chat.push(
      { role: "assistant", content: null, tool_calls: calls },
      ...ids.map((id, j) => ({
        role: "tool",
        tool_call_id: id,
        content: results[j],
      })),
    );
    const blob = blobs[a.down]?.[i];
    if (blob)
      responses.push({
        type: "reasoning",
        ...(a.down === "responses" ? { id: "rs_" + i } : {}),
        summary: [],
        encrypted_content: blob,
      });
    responses.push(
      ...ids.map((id, j) => ({
        type: "function_call",
        call_id: id,
        name,
        arguments: strings[j],
      })),
      ...ids.map((id, j) => ({
        type: "function_call_output",
        call_id: id,
        output: results[j],
      })),
    );
    const reasoning = !blob
      ? []
      : a.down === "messages" && i === 0
        ? [{ type: "redacted_thinking", data: blob }]
        : [{ type: "thinking", thinking: "", signature: blob }];
    messages.push(
      {
        role: "assistant",
        content: [
          ...reasoning,
          ...ids.map((id, j) => ({
            type: "tool_use",
            id,
            name,
            input: args[j],
          })),
        ],
      },
      {
        role: "user",
        content: ids.map((id, j) => ({
          type: "tool_result",
          tool_use_id: id,
          content: results[j],
        })),
      },
    );
    // Gemini binds a call signature to its own Part. Unbound history takes the migration validator.
    const sig = a.down === "gemini" ? (i ? signatureB : signed) : migrated;
    gemini.push(
      {
        role: "model",
        parts: ids.map((id, j) => ({
          functionCall: { name, id, args: args[j] },
          ...(j === 0 ? { thoughtSignature: sig } : {}),
        })),
      },
      {
        role: "user",
        parts: ids.map((id, j) => ({
          functionResponse: { id, name, response: values[j] },
        })),
      },
    );
  }
  if (a.down === "messages" && a.up === "messages")
    data.messages.thinking = { type: "adaptive", display: "omitted" };
  data.chat.messages = chat;
  data.messages.messages = messages;
  data.responses.input = responses;
  data.gemini.contents = gemini;
  yield* historyVariants(a, data);
}

function* historyVariants(a: Axis, data: Inputs): Plan {
  // Sources checked 2026-12-18 · grid.signed
  // https://aistudio.google.com/docs/thought-signatures?generate-content=true
  // https://platform.claude.com/docs/en/build-with-claude/thinking
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(
    a,
    "successive-signed-calls",
    "grid.signed",
    textWires(a, data, flights),
    {
      note: "Carry each step's opaque reasoning blob byte for byte to the target carrier. Chat has no carrier. Gemini call signatures stay bound to their calls. Retain every call and result.",
    },
  );
}

function* missingIds(a: Axis): Plan {
  if (a.down !== "gemini" || a.up === "gemini") return;
  const model = models[a.up];
  const data = input(model);
  const ids = [distinct("east", "history"), distinct("west", "history")];
  const args = [east, west];
  const results = [{ eta: "09:35" }, { eta: "10:40" }];
  data.gemini.contents = [
    { role: "user", parts: [{ text: first }] },
    {
      role: "model",
      parts: args.map((args) => ({ functionCall: { name, args } })),
    },
    {
      role: "user",
      parts: results.map((response) => ({
        functionResponse: { name, response },
      })),
    },
  ];
  data.messages.messages = [
    { role: "user", content: first },
    {
      role: "assistant",
      content: ids.map((id, i) => ({
        type: "tool_use",
        id,
        name,
        input: args[i],
      })),
    },
    {
      role: "user",
      content: ids.map((id, i) => ({
        type: "tool_result",
        tool_use_id: id,
        content: jsonString(results[i]),
      })),
    },
  ];
  data.responses.input = [
    { role: "user", content: first },
    ...ids.map((call_id, i) => ({
      type: "function_call",
      name,
      call_id,
      arguments: jsonString(args[i]),
    })),
    ...ids.map((call_id, i) => ({
      type: "function_call_output",
      call_id,
      output: jsonString(results[i]),
    })),
  ];
  data.chat.messages = [
    { role: "user", content: first },
    {
      role: "assistant",
      content: null,
      tool_calls: ids.map((id, i) => ({
        id,
        type: "function",
        function: { name, arguments: jsonString(args[i]) },
      })),
    },
    ...ids.map((tool_call_id, i) => ({
      role: "tool",
      tool_call_id,
      content: jsonString(results[i]),
    })),
  ];
  // Sources checked 2026-12-18 · grid.signed
  // https://aistudio.google.com/docs/thought-signatures?generate-content=true
  // https://platform.claude.com/docs/en/build-with-claude/thinking
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(a, "generated-ids", "grid.signed", textWires(a, data, flights), {
    note: "Two name-only calls arrive in order. Bind the generated call IDs again at the corresponding result.",
  });
}

function* malformed(a: Axis): Plan {
  if (a.down !== "chat" && a.down !== "responses") return;
  const model = models[a.up];
  for (const [kind, args] of [
    ["broken", '{"pier":"East"'],
    ["scalar", '"East"'],
    ["null", "null"],
    ["array", "[]"],
  ]) {
    const data = input(model);
    const result = "Arguments rejected by the caller.";
    const user = { role: "user", content: first };
    data.chat.messages = [
      user,
      {
        role: "assistant",
        content: null,
        tool_calls: [
          {
            type: "function",
            id: requestId,
            function: { name, arguments: args },
          },
        ],
      },
      { role: "tool", tool_call_id: requestId, content: result },
    ];
    data.responses.input = [
      user,
      { type: "function_call", name, call_id: requestId, arguments: args },
      { type: "function_call_output", call_id: requestId, output: result },
    ];
    if (a.up === "messages" || a.up === "gemini") {
      const request = generationRequest(a.input, perFamily[a.down], {
        body: data[a.down],
      });
      // Sources checked 2026-12-18 · grid.argument
      // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
      // https://platform.claude.com/docs/en/api/messages/create
      // https://aistudio.google.com/docs/function-calling?generate-content=true
      yield deny(
        a,
        "unrepresentable-args-" + kind,
        "grid.argument",
        request,
        "(?:[Aa]rgument|[Tt]ool|[Ff]unction|JSON|参数|工具)",
        model,
        "The target needs an object. Preserve the failure instead of inventing a valid argument.",
      );
    } else {
      // Sources checked 2026-12-18 · grid.argument
      // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
      // https://platform.claude.com/docs/en/api/messages/create
      // https://aistudio.google.com/docs/function-calling?generate-content=true
      yield grid(
        a,
        "literal-args-" + kind,
        "grid.argument",
        textWires(a, data, ["Unable to", " look up."]),
        {
          note: "A string-valued history preserves an earlier invalid call plus the client's error result. No tool executes.",
        },
      );
    }
  }
}

function* unsupported(a: Axis): Plan {
  if (a.down === a.up) return;
  const model = modelFor(a);
  if (a.down === "responses") {
    const reason = "(?:[Pp]ersistent|[Cc]lock|[Dd]eadline|持久|时钟)";
    const body = {
      model: astra,
      input: "Track this timetable.",
      ...clockSettings,
    };
    const client = generationRequest(a.input, perFamily.responses, { body });
    // Sources checked 2026-12-18 · grid.deadline
    // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
    // https://github.com/openai/codex/tree/rust-v0.178.0/codex-rs
    yield deny(
      a,
      "hosted-clock",
      "grid.deadline",
      client,
      reason,
      astra,
      "The selected provider has no hosted deadline, renewal or clock contract. A fixed effort loses these semantics.",
    );
    if (a.input === "sse" || a.input === "ws") {
      const cfg = clientSnapshot({
        ...reference,
        reasoning_effort: "persistent",
      });
      const cli = generationRequest(a.input, codex(a.input, cfg), {
        body: requestBody(a.input, persistentTurn, cfg),
      });
      // Sources checked 2026-12-18 · grid.deadline
      // Codex CLI 0.178.0 · budget items, wire effort and turn metadata.
      // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs#L124-L216
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/responses_metadata.rs#L425-L551
      yield deny(
        a,
        "codex-clock",
        "grid.deadline",
        cli,
        reason,
        astra,
        "Codex marks the persistent turn in developer items and sends disabled on the wire. This target cannot carry the timeline.",
      );
    }
  }
  if (
    (a.down === "gemini" || a.down === "chat") &&
    (a.up === "messages" || a.up === "responses")
  ) {
    const body = prompt(model, "Name two piers.")[a.down];
    if (a.down === "chat") body.n = 2;
    else body.generationConfig = { candidateCount: 2, maxOutputTokens: 512 };
    // Sources checked 2026-12-18 · grid.loss
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
    yield deny(
      a,
      "requires-two",
      "grid.loss",
      generationRequest(a.input, perFamily[a.down], { body }),
      "(?:[Cc]andidate|[Cc]hoice|[Mm]ultiple|\\bn\\b|候选)",
      model,
      "There is no faithful single-call conversion to one candidate. Do not silently take the first result.",
    );
  }
  if (a.down === "messages") {
    const body = input(model).messages;
    body.messages = [
      { role: "user", content: first },
      {
        role: "assistant",
        content: [{ type: "tool_use", id: requestId, name, input: east }],
      },
      {
        role: "user",
        content: [
          {
            type: "tool_result",
            status: "running",
            tool_use_id: requestId,
            content: "Still working.",
          },
        ],
      },
    ];
    body.tools = [
      ...(body.tools as Obj[]),
      { type: "wait_20261101", name: "wait", max_wait_seconds: 60 },
    ];
    // Sources checked 2026-12-18 · grid.loss
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
    yield deny(
      a,
      "running-tool",
      "grid.loss",
      generationRequest(a.input, messagesAPI(currentVersion), { body }),
      "(?:[Tt]ool|[Rr]unning|[Aa]sync|[Ww]ait|工具|异步)",
      model,
      "No compatible asynchronous wait service is configured at this target. A running tool is not complete.",
    );
  }
}

function* midConversation(a: Axis): Plan {
  if (a.down === "gemini") return;
  const model = a.up === "messages" ? "claude-sonnet-5-5" : models[a.up];
  const inputs = input(model);
  const message = {
    role: "system",
    content: "Use only UTC for the following departures.",
  };
  const before = { role: "user", content: first };
  const response = { role: "assistant", content: "Noted." };
  const next = { role: "user", content: later };
  const args = a.down === "messages" ? jsonString(east) : '{"pier":"East"}';
  inputs.chat.messages = [
    before,
    {
      role: "assistant",
      content: null,
      tool_calls: [
        {
          type: "function",
          id: requestId,
          function: { name, arguments: args },
        },
      ],
    },
    { role: "tool", tool_call_id: requestId, content: "09:35" },
    message,
    response,
    next,
  ];
  inputs.responses.input = [
    before,
    { type: "function_call", call_id: requestId, name, arguments: args },
    { type: "function_call_output", call_id: requestId, output: "09:35" },
    message,
    response,
    next,
  ];
  inputs.messages.messages = [
    before,
    {
      role: "assistant",
      content: [{ type: "tool_use", name, id: requestId, input: east }],
    },
    {
      role: "user",
      content: [
        { type: "tool_result", tool_use_id: requestId, content: "09:35" },
      ],
    },
    message,
    response,
    next,
  ];
  const api = {
    ...perFamily,
    messages: messagesAPI(currentVersion, undefined, { auth: "x-api-key" }),
  };
  if (a.up === "gemini") {
    // Sources checked 2026-12-18 · grid.loss
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
    yield deny(
      a,
      "late-instruction",
      "grid.loss",
      generationRequest(a.input, api[a.down], { body: inputs[a.down] }),
      "(?:[Ss]ystem|[Ii]nstruction|[Pp]osition|指令)",
      model,
      "Do not move a later instruction into the global system prompt ahead of earlier tool calls.",
    );
    return;
  }
  const target =
    a.up === "messages" && a.down !== "messages"
      ? {
          ...channel(a, model),
          headers: { "anthropic-version": currentVersion },
        }
      : undefined;
  // Sources checked 2026-12-18 · grid.loss
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield grid(
    a,
    "late-instruction",
    "grid.loss",
    textWires(a, inputs, flights),
    { headers: api, target },
  );
}

export function* historyGrid(a: Axis): Plan {
  // Sources checked 2026-12-18 · grid.nested
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  yield* nested(a);
  // Sources checked 2026-12-18 · grid.signed
  // https://aistudio.google.com/docs/thought-signatures?generate-content=true
  // https://platform.claude.com/docs/en/build-with-claude/thinking
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://aistudio.google.com/api-reference/generate-content
  yield* history(a);
  // Sources checked 2026-12-18 · grid.signed
  // https://aistudio.google.com/docs/thought-signatures?generate-content=true
  // https://platform.claude.com/docs/en/build-with-claude/thinking
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://aistudio.google.com/api-reference/generate-content
  yield* missingIds(a);
  // Sources checked 2026-12-18 · grid.argument
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  yield* malformed(a);
  // Sources checked 2026-12-18 · grid.deadline grid.loss
  // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
  // https://github.com/openai/codex/tree/rust-v0.178.0/codex-rs
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* unsupported(a);
  // Sources checked 2026-12-18 · grid.loss
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* midConversation(a);
}
