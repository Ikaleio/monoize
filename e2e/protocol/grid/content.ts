import { type Obj, type Specimen, live, signal } from "../contract";
import { generationRequest, unimplemented, type Plan } from "../examples";
import { chat, chatChunk, choice } from "../fixtures/chat";
import { gemini, generate } from "../fixtures/gemini";
import {
  answer,
  messages,
  textBlock,
  thoughtBlock,
} from "../fixtures/messages";
import { outputMessage, responses, respond } from "../fixtures/responses";
import {
  imageURI,
  inline,
  pdf,
  pdfURI,
  smallPNG,
  uri,
  wave,
} from "../fixtures/media";
import type { Axis } from "../matrix";
import { identifier, orderedKeys } from "../match";
import { deny, refusal } from "./history";
import {
  type Inputs,
  type Wires,
  envelope,
  grid,
  models,
  perFamily,
  prompt,
  textWires,
} from "./profiles";

const starts = ["North", " pier"];
const question = "When is the next sailing?";
const context = "Keep the exact place name.";
const direction = "Use a 24-hour clock.";
const earlier = "Which pier?";
const place = "North";
const history = [
  { role: "user", content: earlier },
  { role: "assistant", content: place },
  { role: "user", content: earlier },
  { role: "assistant", content: place },
  { role: "user", content: question },
];

function transcript(a: Axis, model: string): Inputs {
  const distinguish = a.down === "chat" || a.down === "responses";
  const first = { role: "system", content: context };
  const second = {
    role: distinguish ? "developer" : "system",
    content: direction,
  };
  return {
    chat: {
      model,
      max_completion_tokens: 512,
      messages: [first, second, ...history],
    },
    responses: {
      model,
      max_output_tokens: 512,
      input: [first, second, ...history],
    },
    messages: {
      model,
      max_tokens: 512,
      system: [
        { type: "text", text: context },
        { type: "text", text: direction },
      ],
      messages: history,
    },
    gemini: {
      model,
      generationConfig: { maxOutputTokens: 512 },
      systemInstruction: { parts: [{ text: context }, { text: direction }] },
      contents: [
        { role: "user", parts: [{ text: earlier }] },
        { role: "model", parts: [{ text: place }] },
        { role: "user", parts: [{ text: earlier }] },
        { role: "model", parts: [{ text: place }] },
        { role: "user", parts: [{ text: question }] },
      ],
    },
  };
}

function media(model: string, kind: "image" | "document"): Inputs {
  const image = kind === "image";
  const before = { type: "text", text: "From this" };
  const after = { type: "text", text: "read the place and time." };
  const chatFile = image
    ? { type: "image_url", image_url: { url: imageURI } }
    : { type: "file", file: { filename: "sailing.pdf", file_data: pdfURI } };
  const claudeFile = image
    ? {
        type: "image",
        source: { type: "base64", media_type: "image/png", data: smallPNG },
      }
    : {
        type: "document",
        title: "sailing.pdf",
        source: { type: "base64", media_type: "application/pdf", data: pdf },
      };
  const responseFile = image
    ? { type: "input_image", image_url: imageURI, detail: "auto" }
    : { type: "input_file", filename: "sailing.pdf", file_data: pdfURI };
  const googleFile = image
    ? inline("image/png", smallPNG)
    : {
        inlineData: {
          mimeType: "application/pdf",
          data: pdf,
          displayName: "sailing.pdf",
        },
      };
  return {
    chat: {
      model,
      max_completion_tokens: 512,
      messages: [{ role: "user", content: [before, chatFile, after] }],
    },
    messages: {
      model,
      max_tokens: 512,
      messages: [{ role: "user", content: [before, claudeFile, after] }],
    },
    responses: {
      model,
      max_output_tokens: 512,
      input: [
        {
          role: "user",
          content: [
            { type: "input_text", text: before.text },
            responseFile,
            { type: "input_text", text: after.text },
          ],
        },
      ],
    },
    gemini: {
      model,
      generationConfig: { maxOutputTokens: 512 },
      contents: [
        {
          role: "user",
          parts: [{ text: before.text }, googleFile, { text: after.text }],
        },
      ],
    },
  };
}

function settings(model: string, which: "zero" | "top-p" | "stop"): Inputs {
  const base = prompt(model, question, 73);
  const stops = ["\n--", "END🌊"];
  const common =
    which === "zero"
      ? { temperature: 0 }
      : which === "top-p"
        ? { top_p: 0.73 }
        : {};
  const output = {
    chat: {
      ...base.chat,
      ...common,
      ...(which === "stop" ? { stop: stops } : {}),
    },
    responses: { ...base.responses, ...common },
    messages: {
      ...base.messages,
      ...common,
      ...(which === "stop" ? { stop_sequences: stops } : {}),
    },
    gemini: {
      ...base.gemini,
      generationConfig: {
        maxOutputTokens: 73,
        ...(which === "stop"
          ? { stopSequences: stops }
          : which === "zero"
            ? { temperature: 0 }
            : { topP: 0.73 }),
      },
    },
  };
  return output;
}

const keys = {
  z_order: { type: "integer" },
  thinking: { type: "boolean" },
  extra_body: {
    type: "object",
    properties: {
      标签: { type: "string", enum: ["北", "南"] },
      tool_calls: { anyOf: [{ type: "string" }, { type: "null" }] },
      "cost.USD": { type: "number" },
    },
    required: ["标签", "tool_calls", "cost.USD"],
    additionalProperties: false,
  },
};
const schema = (ordered: boolean) => ({
  type: "object",
  properties: ordered
    ? orderedKeys({
        ...keys,
        extra_body: {
          ...keys.extra_body,
          properties: orderedKeys(keys.extra_body.properties),
        },
      })
    : keys,
  required: ["z_order", "thinking", "extra_body"],
  additionalProperties: false,
});

function audioInput(model: string): Inputs {
  const audio = wave();
  const before = { type: "text", text: "From this" };
  const after = { type: "text", text: "read the departure time." };
  return {
    chat: {
      model,
      max_completion_tokens: 512,
      messages: [
        {
          role: "user",
          content: [
            before,
            {
              type: "input_audio",
              input_audio: { data: audio, format: "wav" },
            },
            after,
          ],
        },
      ],
    },
    messages: {
      model,
      max_tokens: 512,
      messages: [{ role: "user", content: [before, after] }],
    },
    responses: {
      model,
      max_output_tokens: 512,
      input: [
        {
          role: "user",
          content: [
            { type: "input_text", text: before.text },
            { type: "input_audio", audio_url: uri("audio/wav", audio) },
            { type: "input_text", text: after.text },
          ],
        },
      ],
    },
    gemini: {
      model,
      generationConfig: { maxOutputTokens: 512 },
      contents: [
        {
          role: "user",
          parts: [
            { text: before.text },
            inline("audio/wav", audio),
            { text: after.text },
          ],
        },
      ],
    },
  };
}

function structured(
  model: string,
  ordered: boolean,
  generatedName = false,
): Inputs {
  const base = prompt(model, "Return JSON for the north ticket.");
  const format = schema(ordered);
  const name = generatedName
    ? identifier("schema-name", "^[A-Za-z0-9_-]+$")
    : "ticket";
  return {
    chat: {
      ...base.chat,
      response_format: {
        type: "json_schema",
        json_schema: {
          name,
          strict: true,
          schema: format,
        },
      },
    },
    responses: {
      ...base.responses,
      text: {
        format: { type: "json_schema", name, strict: true, schema: format },
      },
    },
    messages: {
      ...base.messages,
      output_config: { format: { type: "json_schema", schema: format } },
    },
    gemini: {
      ...base.gemini,
      generationConfig: {
        maxOutputTokens: 512,
        responseMimeType: "application/json",
        responseJsonSchema: format,
      },
    },
  };
}

function capped(a: Axis, model: string): Wires {
  const body = prompt(model, "Continue until the output limit.", 17);
  const pieces = ["The pier at", " the far end of the northern"];
  const { id, created, message } = envelope(a);
  return {
    chat: chat(body.chat, pieces, {
      id,
      created,
      finish: "length",
      usage: {
        prompt_tokens: 29,
        completion_tokens: 17,
        total_tokens: 46,
      },
    }),
    messages: answer(body.messages, pieces, {
      id,
      stop: "max_tokens",
      usage: { input_tokens: 29, output_tokens: 17 },
    }),
    responses: responses(
      body.responses,
      [outputMessage(pieces, message, { status: "incomplete" })],
      live(pieces[0], pieces[1]),
      {
        id,
        created,
        status: "incomplete",
        incomplete: "max_output_tokens",
        usage: {
          input_tokens: 29,
          input_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
          output_tokens: 17,
          output_tokens_details: { reasoning_tokens: 0 },
          total_tokens: 46,
        },
      },
    ),
    gemini: generate(body.gemini, pieces, {
      id,
      finish: "MAX_TOKENS",
      usage: {
        promptTokenCount: 29,
        candidatesTokenCount: 17,
        totalTokenCount: 46,
      },
    }),
  };
}

function accountingInputs(a: Axis) {
  const model = {
    chat: "gpt-6.2-sol",
    responses: "gpt-6.2-sol",
    messages: "claude-opus-4-7",
    gemini: "gemini-4-hydrogen",
  }[a.up];
  const sections = [
    "Ferry schedule revision. ".repeat(900),
    "New route. ".repeat(155),
    "Other departures. ".repeat(900) + question,
  ];
  const body = prompt(model, sections.join(""), 4096);
  if (a.down !== "gemini" && a.up !== "gemini") {
    const markup = (type: string) =>
      sections.map((text, i) => ({
        type,
        text,
        ...(i < 2 ? { prompt_cache_breakpoint: { mode: "explicit" } } : {}),
      }));
    body.chat.messages = [{ role: "user", content: markup("text") }];
    body.responses.input = [{ role: "user", content: markup("input_text") }];
    body.chat.prompt_cache_options = { mode: "explicit" };
    body.responses.prompt_cache_options = { mode: "explicit" };
    body.messages.messages = [
      {
        role: "user",
        content: sections.map((text, i) => ({
          type: "text",
          text,
          ...(i < 2 ? { cache_control: { type: "ephemeral" } } : {}),
        })),
      },
    ];
  }
  if (a.up === "gemini" && a.down === "gemini")
    body.gemini.cacheControl = { mode: "OFF" };
  body.chat.reasoning_effort = "high";
  body.responses.reasoning = { effort: "high" };
  body.messages.thinking = { type: "adaptive", display: "omitted" };
  body.messages.output_config = { effort: "high" };
  body.gemini.generationConfig = {
    maxOutputTokens: 4096,
    thinkingConfig: { thinkingLevel: "HIGH", includeThoughts: false },
  };
  return body;
}

function accounting(a: Axis): Wires {
  const body = accountingInputs(a);
  const { id, created, completed, message } = envelope(a);
  // A Google prompt total includes cached reads. It has no separate cache-write counter.
  const readOnly = a.up === "gemini";
  const claudeInput = {
    input_tokens: readOnly ? 4096 : 3584,
    cache_read_input_tokens: 4096,
    ...(readOnly ? {} : { cache_creation_input_tokens: 512 }),
  };
  const claude = {
    ...claudeInput,
    output_tokens: 47,
    output_tokens_details: { thinking_tokens: 11 },
  };
  const pieces = ["North pier,", " sailing at 09:35."];
  return {
    chat: chat(body.chat, pieces, {
      id,
      created,
      usage: {
        prompt_tokens: 8192,
        completion_tokens: 47,
        total_tokens: 8239,
        prompt_tokens_details: {
          cached_tokens: 4096,
          ...(readOnly ? {} : { cache_write_tokens: 512 }),
        },
        completion_tokens_details: { reasoning_tokens: 11 },
      },
    }),
    messages: messages(
      body.messages,
      [
        ...(a.up === "messages" ? [thoughtBlock([""], "c2lnLWNhY2hl")] : []),
        textBlock(pieces),
      ],
      live("North pier,", "09:35"),
      {
        id,
        usage: claude,
        startUsage: { ...claudeInput, output_tokens: 1 },
        deltaUsage: {
          output_tokens: 47,
          output_tokens_details: { thinking_tokens: 11 },
        },
      },
    ),
    responses: respond(
      body.responses,
      pieces,
      {
        id,
        created,
        completed,
        usage: {
          input_tokens: 8192,
          input_tokens_details: {
            cached_tokens: 4096,
            ...(readOnly ? {} : { cache_write_tokens: 512 }),
          },
          output_tokens: 47,
          output_tokens_details: { reasoning_tokens: 11 },
          total_tokens: 8239,
        },
      },
      message,
    ),
    gemini: gemini(
      body.gemini,
      [
        {
          text: pieces.join(""),
          ...(readOnly ? { thoughtSignature: "c2lnLWNsaWVudA==" } : {}),
        },
      ],
      [
        [{ text: pieces[0] }],
        [
          {
            text: pieces[1],
            ...(readOnly ? { thoughtSignature: "c2lnLWNsaWVudA==" } : {}),
          },
        ],
      ],
      live("North pier,", "09:35"),
      {
        id,
        usage: {
          promptTokenCount: 8192,
          cachedContentTokenCount: 4096,
          candidatesTokenCount: 36,
          thoughtsTokenCount: 11,
          totalTokenCount: 8239,
        },
      },
    ),
  };
}

function candidates(a: Axis, model: string, truncated = false): Wires {
  const cap = truncated ? 4 : 512;
  const body = prompt(model, "Give two alternatives.", cap);
  const pieces = ["North", " pier"];
  const wires = textWires(a, body, pieces);
  const { id, created } = envelope(a);
  const meta = { id, created, usage: null };
  const count = truncated ? 6 : 12;
  const usage = {
    prompt_tokens: 22,
    completion_tokens: count,
    total_tokens: 22 + count,
  };
  const suffix = truncated ? " dock via north" : " dock";
  const witness = truncated
    ? live(signal("East", "text", 1), signal("dock", "text", 1))
    : live(signal("North", "text", 0), signal("pier", "text", 0));
  const north = { role: "assistant", content: "North pier", refusal: null };
  const east = { role: "assistant", content: "East" + suffix, refusal: null };
  const chunk = (changes: Obj[]) => chatChunk(model, changes, meta);
  wires.chat = {
    ...wires.chat,
    gate: witness,
    body: { ...body.chat, n: 2 },
    result: {
      id,
      model,
      created,
      object: "chat.completion",
      usage,
      choices: [
        { index: 0, message: north, logprobs: null, finish_reason: "stop" },
        {
          index: 1,
          message: east,
          logprobs: null,
          finish_reason: truncated ? "length" : "stop",
        },
      ],
    },
    events: [
      chunk([
        choice({ role: "assistant" }),
        choice({ role: "assistant" }, null, 1),
      ]),
      chunk([
        choice({ content: "North" }),
        choice({ content: "East" }, null, 1),
      ]),
      chunk([
        choice({ content: " pier" }),
        choice({ content: suffix }, null, 1),
      ]),
      chunk([choice({}, "stop"), choice({}, truncated ? "length" : "stop", 1)]),
      chatChunk(model, [], { id, created, usage }),
    ],
  };
  const candidate = (index: number, text: string, last: boolean) => ({
    index,
    content: { role: "model", parts: [{ text }] },
    ...(last
      ? { finishReason: index === 1 && truncated ? "MAX_TOKENS" : "STOP" }
      : {}),
  });
  const google = (a: string, b: string, last: boolean) => ({
    responseId: id,
    modelVersion: model,
    candidates: [candidate(0, a, last), candidate(1, b, last)],
    ...(last
      ? {
          usageMetadata: {
            promptTokenCount: 22,
            candidatesTokenCount: count,
            totalTokenCount: 22 + count,
          },
        }
      : {}),
  });
  wires.gemini = {
    ...wires.gemini,
    gate: witness,
    body: {
      ...body.gemini,
      generationConfig: { maxOutputTokens: cap, candidateCount: 2 },
    },
    result: google("North pier", "East" + suffix, true),
    events: [google("North", "East", false), google(" pier", suffix, true)],
  };
  return wires;
}

function splitFinish(a: Axis, model: string): Wires {
  const body = prompt(model, "Give two possible piers.");
  const wires = textWires(a, body, ["North", " pier"]);
  const { id, created } = envelope(a);
  const gate = live(signal("North", "text", 0), signal("pier", "text", 0));
  const chunk = (choices: Obj[]) =>
    chatChunk(model, choices, { id, created, usage: null });
  const usage = { prompt_tokens: 22, completion_tokens: 2, total_tokens: 24 };
  wires.chat = {
    ...wires.chat,
    gate,
    body: { ...body.chat, n: 2 },
    result: {
      model,
      id,
      created,
      usage,
      object: "chat.completion",
      choices: [
        {
          index: 0,
          message: { role: "assistant", content: "North pier", refusal: null },
          finish_reason: "stop",
          logprobs: null,
        },
        {
          index: 1,
          message: { role: "assistant", content: null, refusal: null },
          finish_reason: "content_filter",
          logprobs: null,
        },
      ],
    },
    events: [
      chunk([
        choice({ role: "assistant" }),
        choice({ role: "assistant" }, null, 1),
      ]),
      chunk([choice({}, "content_filter", 1)]),
      chunk([choice({ content: "North" })]),
      chunk([choice({ content: " pier" })]),
      chunk([choice({}, "stop")]),
      chatChunk(model, [], { id, created, usage }),
    ],
  };
  const safe = (text: string) => ({
    index: 0,
    content: { role: "model", parts: [{ text }] },
  });
  const blocked = { index: 1, finishReason: "SAFETY" };
  const meta = { responseId: id, modelVersion: model };
  const usageMetadata = {
    promptTokenCount: 22,
    candidatesTokenCount: 2,
    totalTokenCount: 24,
  };
  wires.gemini = {
    ...wires.gemini,
    gate,
    body: {
      ...body.gemini,
      generationConfig: { maxOutputTokens: 512, candidateCount: 2 },
    },
    result: {
      ...meta,
      candidates: [{ ...safe("North pier"), finishReason: "STOP" }, blocked],
      usageMetadata,
    },
    events: [
      { ...meta, candidates: [blocked] },
      { ...meta, candidates: [safe("North")] },
      {
        ...meta,
        candidates: [{ ...safe(" pier"), finishReason: "STOP" }],
        usageMetadata,
      },
    ],
  };
  return wires;
}

/** Between two protocols the gateway carries one answer, and refuses a request for more. */
function severalAnswers(a: Axis, spec: Specimen) {
  if (a.down === a.up) return spec;
  return unimplemented(
    spec,
    refusal(a, "multiple choices or candidates"),
    "URP holds one answer. The others only survive in the native layout, which another protocol cannot read.",
  );
}

export function* contentGrid(a: Axis): Plan {
  const model = models[a.up];
  const unicode = textWires(
    a,
    prompt(model, '  E\u0301té "🛟" [x] \r\n海岸\\\n'),
    [" 北⚓", " e\u0301\t🌾", "。  \n"],
  );
  unicode[a.up].fragment = true;
  // Sources checked 2026-12-18 · grid.text
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(a, "unicode", "grid.text", unicode);
  // Sources checked 2026-12-18 · grid.history
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(
    a,
    "transcript",
    "grid.history",
    textWires(a, transcript(a, model), ["09:", "35"]),
  );
  for (const key of ["zero", "top-p", "stop"] as const) {
    if (key === "stop" && (a.down === "responses" || a.up === "responses"))
      continue;
    const inputs = settings(model, key);
    const samples = textWires(a, inputs, starts);
    if (key === "stop" && a.up === "messages")
      samples.messages = answer(inputs.messages, starts, {
        id: envelope(a).id,
        stop: "stop_sequence",
        stopSequence: "END🌊",
      });
    // Sources checked 2026-12-18 · grid.control
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://aistudio.google.com/api-reference/generate-content
    yield grid(
      a,
      "control-" + key,
      "grid.control",
      samples,
      key === "stop" && a.up === "messages" && a.down !== "messages"
        ? {
            note: "The target finish marker cannot identify which stop sequence matched.",
          }
        : {},
    );
  }
  if ([a.up, a.down].every((v) => v === "chat" || v === "gemini")) {
    // Sources checked 2026-12-18 · grid.control
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://aistudio.google.com/api-reference/generate-content
    yield severalAnswers(
      a,
      grid(a, "two-candidates", "grid.control", candidates(a, model)),
    );
    // Sources checked 2026-12-18 · grid.loss
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield severalAnswers(
      a,
      grid(a, "two-terminals", "grid.loss", candidates(a, model, true)),
    );
    // Sources checked 2026-12-18 · grid.loss
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    // https://platform.claude.com/docs/en/api/messages/create
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield severalAnswers(
      a,
      grid(a, "candidate-safety", "grid.loss", splitFinish(a, model)),
    );
  }
  const strict = textWires(a, structured(model, false), [
    '{"z_order":0,"thinking":false,',
    '"extra_body":{"标签":"北",',
    '"tool_calls":null,"cost.USD":2.5}}',
  ]);
  const namelessSchema = a.down === "messages" || a.down === "gemini";
  const upstream = generationRequest(a.output, perFamily[a.up], {
    ...strict[a.up],
    body: structured(model, true, namelessSchema)[a.up],
  });
  // Sources checked 2026-12-18 · grid.schema grid.extra
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(a, "schema", "grid.schema grid.extra", strict, {
    upstream,
    note: "Accept any valid generated schema name when the source protocol has no schema name. Keep the application keys in declaration order.",
  });
  yield* contentGridExtension(model, a);
  if (a.up !== "messages" && a.down !== "messages") {
    const safety_identifier = "subject_8bca513";
    const inputs = prompt(model, question);
    inputs.chat.safety_identifier = safety_identifier;
    inputs.responses.safety_identifier = safety_identifier;
    inputs.gemini.labels = { safety_identifier };
    // Sources checked 2026-12-18 · grid.safetyId
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield grid(
      a,
      "safety-identifier",
      "grid.safetyId",
      textWires(a, inputs, starts),
    );
  }
}

function* contentGridExtension(model: string, a: Axis): Plan {
  const extension = textWires(a, prompt(model, question), starts);
  const source = extension[a.down];
  const privateBody = {
    ...source.body,
    x_private_profile: {
      retain: null,
      signed: "not-transferable",
      parts: [[], false],
    },
  };
  const scopedHeader = {
    chat: "x-profile-chat",
    messages: "x-claude-code-session-id",
    responses: "x-codex-turn-state",
    gemini: "x-profile-google",
  }[a.down];
  const scoped = {
    ...source,
    body: privateBody,
    headers: { [scopedHeader]: "scope-example-17" },
  };
  const client = generationRequest(a.input, perFamily[a.down], scoped);
  const privateOutput = {
    x_profile_output: { opaque: null, signed: ["local", false] },
  };
  const remote = extension[a.up];
  extension[a.up] = {
    ...remote,
    result: { ...remote.result, ...privateOutput },
    events: remote.events.map((event, n) =>
      n === 1 ? { ...event, ...privateOutput } : event,
    ),
  };
  const upstreamScoped =
    a.up === a.down
      ? generationRequest(a.output, perFamily[a.up], scoped)
      : {
          ...generationRequest(a.output, perFamily[a.up], remote),
          absentHeaders: [scopedHeader],
        };
  // Sources checked 2026-12-18 · grid.extra
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(a, "scope", "grid.extra", extension, {
    client,
    upstream: upstreamScoped,
    note: "Synthetic extension probe. Confine unknown request and response fields to the native protocol.",
  });
  // Sources checked 2026-12-18 · grid.vision
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(
    a,
    "image",
    "grid.vision",
    textWires(a, media(model, "image"), starts),
  );
  // Sources checked 2026-12-18 · grid.files
  // https://developers.openai.com/api/docs/guides/file-inputs
  // https://platform.claude.com/docs/en/api/messages/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(
    a,
    "pdf",
    "grid.files",
    textWires(a, media(model, "document"), starts),
  );
  if (a.down !== "messages") {
    const audioInputs = audioInput(model);
    if (a.up === "messages") {
      // Sources checked 2026-12-18 · grid.files
      // https://developers.openai.com/api/docs/guides/audio
      // https://platform.claude.com/docs/en/api/messages/create
      // https://aistudio.google.com/api-reference/generate-content
      yield deny(
        a,
        "audio-unavailable",
        "grid.files",
        generationRequest(a.input, perFamily[a.down], {
          body: audioInputs[a.down],
        }),
        "(?:[Aa]udio|[Mm]edia|音频|媒体)",
        model,
        "Anthropic Messages does not accept audio input blocks. Reject instead of silently dropping audio.",
      );
    } else {
      // Sources checked 2026-12-18 · grid.files
      // https://developers.openai.com/api/docs/guides/audio
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      // https://aistudio.google.com/api-reference/generate-content
      yield grid(a, "audio", "grid.files", textWires(a, audioInputs, starts));
    }
  }
  // Sources checked 2026-12-18 · grid.finish
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/api/messages/create
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(a, "limit", "grid.finish", capped(a, model));
  // Sources checked 2026-12-18 · grid.usage
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://platform.claude.com/docs/en/build-with-claude/prompt-caching
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://aistudio.google.com/api-reference/generate-content
  yield grid(a, "accounting", "grid.usage", accounting(a), {
    note: "Keep an unreported Google write count absent. Preserve explicit breakpoint locations when both protocols support them. TTL policies differ.",
  });
}
