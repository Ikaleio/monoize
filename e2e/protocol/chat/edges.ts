import { both, live, signal, type Obj } from "../contract";
import { generationReply, route, same, variants, type Plan } from "../examples";
import {
  chat,
  chatAPI,
  chatCases,
  chatChunk,
  chatInput,
  choice,
  functionCall,
} from "../fixtures/chat";
import { badChat, rejected } from "../fixtures/failure";
import { imageURI, pdfURI } from "../fixtures/media";
import { scores, scoreError, moderation } from "../fixtures/moderation";
import { service, tool } from "./vendors";

const question = "Return the harbor name.";
const text = { type: "text", text: "Map." };
const image = { type: "image_url", image_url: { url: imageURI } };
const user = { role: "user", content: question };
const functions = (n: number) =>
  Array.from({ length: n }, (_, i) => ({ name: "fn_" + i }));

function* limits(): Plan {
  for (const seed of ["-9223372036854775808", "9223372036854775807"]) {
    const value = chat(chatInput("Save this seed."));
    // Sources checked 2026-12-18 · chat.sampling
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* variants(
      "chat/sampling/int64-" + (seed.startsWith("-") ? "min" : "max"),
      "chat.sampling",
      both,
      route("chat_completion", "gpt-4.1"),
      (mode) => {
        const flags =
          mode === "sse"
            ? ',"stream":true,"stream_options":{"include_usage":true}'
            : "";
        const raw =
          '{"model":"gpt-4.1","messages":[{"role":"user","content":"Save this seed."}],"seed":' +
          seed +
          flags +
          "}";
        return same(
          { path: "/v1/chat/completions", raw, numericJSON: true },
          generationReply(mode, chatAPI, value),
          mode === "sse" ? value.gate : undefined,
        );
      },
    );
  }
  const metadata = Object.fromEntries(
    Array.from({ length: 16 }, (_, i) => [
      String(i).padStart(64, "k"),
      "w".repeat(512),
    ]),
  );
  // Sources checked 2026-12-18 · chat.controls
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/metadata/max",
    "chat.controls",
    chat(chatInput(question, { store: true, metadata }), ["East", " bay."], {
      complete: { metadata },
    }),
  );
  // Sources checked 2026-12-18 · chat.tools
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/tools/bounds",
    "chat.tools",
    chat(
      chatInput(question, {
        tools: [
          {
            type: "function",
            function: { name: "F".repeat(64), strict: null },
          },
        ],
        tool_choice: "none",
      }),
    ),
  );
  // Sources checked 2026-12-18 · chat.legacy
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/legacy/128",
    "chat.legacy",
    chat(
      chatInput(
        question,
        { functions: functions(128), function_call: "none" },
        "gpt-4o",
      ),
    ),
  );
  for (const [tag, params] of Object.entries({
    keys: { metadata: { ...metadata, extra: "y" } },
    longKey: { metadata: { ["k".repeat(65)]: "v" } },
    longValue: { metadata: { k: "v".repeat(513) } },
    services: { functions: functions(129) },
    empty: { functions: [] },
    name: { tools: [{ type: "function", function: { name: "n".repeat(65) } }] },
    space: { tools: [{ type: "function", function: { name: "pier time" } }] },
    emptyStop: { stop: [] },
    samples: { n: 129 },
  }))
    // Sources checked 2026-12-18 · chat.errors
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/limits/" + tag,
      "chat.errors",
      chatInput(question, params),
      Object.keys(params)[0],
      "Invalid request dimension.",
    );
  yield* limitsRejectOptions();
}

function* limitsRejectOptions(): Plan {
  // Sources checked 2026-12-18 · chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* rejected(
    "chat/stream/reject-options",
    "chat.errors",
    chatAPI,
    chatInput(question, { stream_options: { include_usage: true } }),
    {
      message: "Streaming options require streaming.",
      param: "stream_options",
    },
    { modes: ["json"] },
  );
  for (const model of ["gpt-5.2", "gpt-5.4"])
    for (const [key, value] of Object.entries({
      temperature: 0.21,
      top_p: 0.9,
      logprobs: true,
    })) {
      const extra = { [key]: value };
      const body = chatInput(
        question,
        { ...extra, reasoning_effort: "none" },
        model,
      );
      // Sources checked 2026-12-18 · chat.reason chat.sampling
      // https://developers.openai.com/api/docs/guides/reasoning
      // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
      // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
      yield* chatCases(
        "chat/effort-gate/" + model + "-" + key,
        "chat.reason chat.sampling",
        chat(body),
      );
      // Sources checked 2026-12-18 · chat.reason chat.errors
      // https://developers.openai.com/api/docs/guides/reasoning
      // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
      // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
      // https://developers.openai.com/api/docs/guides/error-codes
      yield* badChat(
        "chat/effort-gate/reject-" + model + "-" + key,
        "chat.reason chat.errors",
        chatInput(question, { ...extra, reasoning_effort: "medium" }, model),
        key,
        "Requires none effort.",
      );
    }
  for (const model of ["gpt-6.2-sol", "gpt-6.2-astra", "gpt-6.3-astra"]) {
    // Sources checked 2026-12-18 · chat.controls chat.errors
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/no-flex/" + model,
      "chat.controls chat.errors",
      chatInput(question, { service_tier: "flex" }, model),
      "service_tier",
      "Flex is not available.",
    );
  }
  // Sources checked 2026-12-18 · chat.controls
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/headers",
    "chat.controls",
    chat(chatInput(question), ["North", " quay."], {
      headers: { "x-client-request-id": "x".repeat(512) },
      replyHeaders: {
        "x-request-id": "req_returned",
        "x-ratelimit-remaining-project-tokens": "1735",
        "x-ratelimit-limit-requests": "120",
        "x-ratelimit-reset-tokens": "1m2s",
      },
    }),
  );
  // Sources checked 2026-12-18 · chat.controls chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* rejected(
    "chat/headers/over",
    "chat.controls chat.errors",
    { ...chatAPI, headers: { "x-client-request-id": "x".repeat(513) } },
    chatInput(question),
    { message: "Client request ID is too long.", param: "X-Client-Request-Id" },
  );
}

function* history(): Plan {
  const previous = functionCall("call_demo", service, '{"city":"Taipei"}');
  const block = {
    role: "assistant",
    content: "Checking.",
    tool_calls: [previous],
  };
  // Sources checked 2026-12-18 · chat.roles chat.tools
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/history/mixed",
    "chat.roles chat.tools",
    chat({
      model: "gpt-4.1",
      tools: [tool],
      messages: [
        user,
        { role: "assistant", refusal: "Not available.", content: null },
        user,
        block,
        { role: "tool", tool_call_id: previous.id, content: "" },
        user,
      ],
    }),
  );
  const invalid: Record<string, Obj[]> = {
    empty: [],
    emptyParts: [{ role: "user", content: [] }],
    assistantMixed: [
      user,
      {
        role: "assistant",
        content: [text, { type: "refusal", refusal: "No." }],
      },
      user,
    ],
    system: [{ role: "system", content: [image] }, user],
    developer: [{ role: "developer", content: [image] }, user],
    tool: [
      user,
      block,
      { role: "tool", tool_call_id: previous.id, content: [image] },
    ],
  };
  for (const [name, messages] of Object.entries(invalid))
    // Sources checked 2026-12-18 · chat.roles chat.errors
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/messages/reject-" + name,
      "chat.roles chat.errors",
      { model: "gpt-4.1", messages },
      "messages",
      "Invalid message content.",
    );
  const marker = { mode: "explicit" };
  // Sources checked 2026-12-18 · chat.cache chat.parts
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/cache/media",
    "chat.cache chat.parts",
    chat(
      chatInput(
        [
          { ...image, prompt_cache_breakpoint: marker },
          {
            type: "file",
            file: { filename: "daily.pdf", file_data: pdfURI },
            prompt_cache_breakpoint: marker,
          },
          text,
        ],
        { prompt_cache_options: { mode: "explicit" } },
        "gpt-6.2-sol",
      ),
    ),
  );
  yield* historyChatCache();
}

function* historyChatCache(): Plan {
  // Sources checked 2026-12-18 · chat.cache
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/cache/55",
    "chat.cache",
    chat(chatInput(question, { prompt_cache_retention: "24h" }, "gpt-5.5")),
  );
  // Sources checked 2026-12-18 · chat.cache chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* badChat(
    "chat/cache/55-denied",
    "chat.cache chat.errors",
    chatInput(question, { prompt_cache_retention: "in_memory" }, "gpt-5.5"),
    "prompt_cache_retention",
    "This model requires 24h.",
  );
  for (const [tag, schema] of Object.entries({
    required: {
      type: "object",
      properties: { n: { type: "integer" } },
      additionalProperties: false,
    },
    open: { type: "object", properties: {}, required: [] },
    root: { anyOf: [{ type: "null" }, { type: "number" }] },
  })) {
    const args = {
      response_format: {
        type: "json_schema",
        json_schema: { name: "format", strict: true, schema },
      },
    };
    // Sources checked 2026-12-18 · chat.format chat.errors
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/strict/schema-" + tag,
      "chat.format chat.errors",
      chatInput(question, args),
      "response_format",
      "Invalid strict schema.",
    );
    // Sources checked 2026-12-18 · chat.tools chat.errors
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/strict/tool-" + tag,
      "chat.tools chat.errors",
      chatInput(question, {
        tools: [
          {
            type: "function",
            function: { name: "lookup", parameters: schema, strict: true },
          },
        ],
      }),
      "tools[0].function.parameters",
      "Invalid tool schema.",
    );
  }
  // Sources checked 2026-12-18 · chat.format chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* badChat(
    "chat/json-context",
    "chat.format chat.errors",
    chatInput(question, { response_format: { type: "json_object" } }),
    "messages",
    "Mention JSON in the conversation.",
  );
}

function* trailers(): Plan {
  const mod = { input: scoreError, output: scores(false) };
  const wire = chat(
    chatInput(question, { moderation: moderation() }),
    ["Some", " answer."],
    {
      usage: null,
      complete: { moderation: mod },
    },
  );
  wire.events.push(chatChunk("gpt-4.1", [], { moderation: mod }));
  // Sources checked 2026-12-18 · chat.moderation chat.usage
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/moderation/no-usage",
    "chat.moderation chat.usage",
    wire,
  );
  // Sources checked 2026-12-18 · chat.moderation chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* badChat(
    "chat/moderation/model",
    "chat.moderation chat.errors",
    chatInput(question, {
      moderation: { model: "omni-moderation-csam-latest" },
    }),
    "moderation.model",
    "Unsupported inline model.",
  );
  const interrupted = chat(chatInput(question, { tools: [tool] }), [], {
    gate: live(signal("city", "arguments"), signal("Tai", "arguments")),
    deltas: [
      {
        tool_calls: [
          {
            index: 0,
            type: "function",
            id: "call_abort",
            function: { name: service, arguments: '{"city":"' },
          },
        ],
      },
      { tool_calls: [{ index: 0, function: { arguments: "Tai" } }] },
    ],
  });
  interrupted.disconnect = true;
  interrupted.events = interrupted.events.slice(0, 3);
  // Sources checked 2026-12-18 · chat.errors chat.stream live.failure
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/streaming-events
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield* variants(
    "chat/tool-interruption",
    "chat.errors chat.stream live.failure",
    ["sse"] as const,
    route("chat_completion", "gpt-4.1"),
    (mode) => {
      const client = {
        path: "/v1/chat/completions",
        body: {
          ...interrupted.body,
          stream: true,
          stream_options: { include_usage: true },
        },
      };
      return same(
        client,
        generationReply(mode, chatAPI, interrupted),
        interrupted.gate,
      );
    },
  );
  const empty = chat(
    chatInput(question, {
      tools: [{ type: "function", function: { name: "now" } }],
    }),
    [],
    {
      message: {
        role: "assistant",
        content: null,
        refusal: null,
        tool_calls: [functionCall("call_zero", "now", "{}")],
      },
      deltas: [
        {
          tool_calls: [
            {
              index: 0,
              type: "function",
              id: "call_zero",
              function: { name: "now", arguments: "{}" },
            },
          ],
        },
      ],
      finish: "tool_calls",
      gate: { control: "no-output" },
    },
  );
  // Sources checked 2026-12-18 · chat.tools
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases("chat/tools/empty-object", "chat.tools", empty);
  const interleaved = chat(chatInput(question), ["Sector", " green."], {
    include: false,
  });
  interleaved.events.splice(
    1,
    0,
    chatChunk("gpt-4.1", [choice({ content: "" })]),
  );
  // Sources checked 2026-12-18 · chat.usage
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases("chat/usage/stream-off", "chat.usage", interleaved);
}

export function* edges(): Plan {
  yield* limits();
  yield* history();
  yield* trailers();
}
