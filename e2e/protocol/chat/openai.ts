import {
  both,
  comment,
  data,
  done,
  json,
  live,
  request,
  signal,
  stream,
  type Obj,
} from "../contract";
import {
  dialogue,
  generationRequest,
  nativeGeneration,
  route,
  same,
  variants,
  type Plan,
} from "../examples";
import {
  basicChat,
  chat,
  chatAPI,
  chatCases,
  chatChunk,
  chatInput,
  choice,
} from "../fixtures/chat";
import { openaiError } from "../fixtures/errors";
import { badChat, rejected } from "../fixtures/failure";
import { moderation, scoreError, scores } from "../fixtures/moderation";
import { astra } from "../fixtures/responses";

const question = "Name the ferry terminal.";
const model = basicChat;

function* base(): Plan {
  yield* baseChatParticipants();
  for (const tier of ["auto", "default", "flex", "priority", "fast", "scale"]) {
    const actual =
      tier === "auto" ? "default" : tier === "fast" ? "priority" : tier;
    const selected =
      tier === "scale"
        ? "gpt-4o"
        : tier === "flex"
          ? "gpt-6.1-sol"
          : "gpt-6.2-sol";
    // Sources checked 2026-12-18 · chat.controls
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases(
      "chat/tier/" + tier,
      "chat.controls",
      chat(
        chatInput(question, { service_tier: tier, store: false }, selected),
        ["North", " dock."],
        {
          common: { service_tier: actual },
        },
      ),
      {},
      chatAPI,
      tier === "scale" ? "Historical tier from the Chat schema." : undefined,
    );
  }
  for (const [tag, params] of Object.entries({
    min: {
      temperature: 0,
      frequency_penalty: -2,
      presence_penalty: -2,
      max_tokens: 16,
      seed: -88,
      stop: "END",
    },
    max: {
      temperature: 2,
      frequency_penalty: 2,
      presence_penalty: 2,
      max_completion_tokens: 62,
      seed: 3244893,
      stop: ["\r\n", "###", "</s>", "结"],
    },
    zero: {
      top_p: 0,
      seed: 0,
      presence_penalty: 0,
      frequency_penalty: 0,
      n: 1,
      logit_bias: { "0": 0, "413": -100, "509": 100 },
    },
    one: { top_p: 1, stop: ["done"], logit_bias: {} },
  })) {
    // Sources checked 2026-12-18 · chat.sampling
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases(
      "chat/sampling/" + tag,
      "chat.sampling",
      chat(chatInput(question, params), ["Turn", " left."], {
        common: { system_fingerprint: "fp_8341c0b5" },
      }),
    );
  }
  for (const [key, value] of Object.entries({
    temperature: 2.01,
    top_p: -0.1,
    logit_bias: { 42: 101 },
    frequency_penalty: -2.1,
    presence_penalty: 3,
    n: 0,
    stop: ["a", "b", "c", "d", "e"],
    top_logprobs: 21,
  })) {
    // Sources checked 2026-12-18 · chat.sampling chat.errors
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/sampling/reject-" + key,
      "chat.sampling chat.errors",
      chatInput(question, {
        [key]: value,
        ...(key === "top_logprobs" ? { logprobs: true } : {}),
      }),
      key,
      "Out of range: " + key,
    );
  }
  // Sources checked 2026-12-18 · chat.logprobs chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* badChat(
    "chat/need-logprobs",
    "chat.logprobs chat.errors",
    chatInput(question, { top_logprobs: 1 }),
    "top_logprobs",
    "logprobs must be true.",
  );
  const streaming = chat(chatInput(question, { stream: false }));
  // Sources checked 2026-12-18 · chat.controls
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* variants(
    "chat/explicit-false",
    "chat.controls",
    ["json"] as const,
    route("chat_completion", model),
    (mode) => nativeGeneration(mode, chatAPI, streaming),
  );
}

function* baseChatParticipants(): Plan {
  const messages = [
    {
      role: "system",
      name: "account",
      content: [{ type: "text", text: "Keep the user's spelling." }],
    },
    { role: "developer", name: "timetable", content: "Give a short answer." },
    { role: "user", name: "alice", content: "海风" },
    {
      role: "assistant",
      name: "agent",
      content: [{ type: "text", text: "Sea breeze" }],
    },
    { role: "user", name: "bob", content: [{ type: "text", text: "And?" }] },
    {
      role: "assistant",
      content: [{ type: "refusal", refusal: "I cannot tell yet." }],
    },
    { role: "user", name: "alice", content: question },
  ];
  // Sources checked 2026-12-18 · chat.roles chat.parts
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/participants",
    "chat.roles chat.parts",
    chat({ model, messages }),
  );
  // Sources checked 2026-12-18 · chat.controls
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/metadata",
    "chat.controls",
    chat(
      chatInput(
        question,
        {
          store: true,
          metadata: { application: "ferry", tag: "现 行", version: "0" },
          safety_identifier: "a".repeat(128),
          user: "previous-legacy-id",
        },
        "gpt-4.1-2025-04-14",
      ),
      ["North", " pier."],
      {
        complete: {
          metadata: { application: "ferry", tag: "现 行", version: "0" },
        },
        replyHeaders: {
          "x-request-id": "req_chatProfile001",
          "openai-processing-ms": "457",
        },
      },
    ),
  );
  // Sources checked 2026-12-18 · chat.controls chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* badChat(
    "chat/safety-id-too-long",
    "chat.controls chat.errors",
    chatInput(question, { safety_identifier: "a".repeat(129) }),
    "safety_identifier",
    "Maximum length is 128.",
  );
  const unset = {
    seed: null,
    service_tier: null,
    store: null,
    frequency_penalty: null,
    presence_penalty: null,
    stop: null,
    top_p: null,
    logprobs: null,
    user: null,
    metadata: null,
    safety_identifier: null,
    logit_bias: null,
    temperature: null,
    n: null,
    max_completion_tokens: null,
  };
  // Sources checked 2026-12-18 · chat.controls chat.sampling
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/null-controls",
    "chat.controls chat.sampling",
    chat(chatInput(question, unset)),
  );
  // Sources checked 2026-12-18 · chat.controls chat.sampling
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/default-controls",
    "chat.controls chat.sampling",
    chat(chatInput(question)),
  );
}

function* tokenScores(): Plan {
  for (const refused of [false, true])
    for (const k of [0, 2, 20]) {
      const tokens = refused ? ["I cannot", " answer."] : ["船", "票"];
      const score = (token: string, i: number) => ({
        token,
        bytes: i ? null : [...Buffer.from(token)],
        logprob: i ? -9999 : -0.0155,
        top_logprobs: k
          ? [
              {
                token: i ? "!" : token,
                bytes: [...Buffer.from(i ? "!" : token)],
                logprob: -0.0155,
              },
              { token: "?", bytes: null, logprob: -5.7 },
            ]
          : [],
      });
      const byToken = tokens.map(score);
      const field = refused ? "refusal" : "content";
      const probs = (rows: Obj[]) => ({
        content: null,
        refusal: null,
        [field]: rows,
      });
      const message = {
        role: "assistant",
        content: null,
        refusal: null,
        [field]: tokens.join(""),
      };
      const body = chatInput(question, { logprobs: true, top_logprobs: k });
      const value = chat(body, tokens, { include: false });
      value.result.choices = [
        { index: 0, message, logprobs: probs(byToken), finish_reason: "stop" },
      ];
      const unit = (text: string) => signal(text, refused ? "refusal" : "text");
      value.gate = live(unit(tokens[0]), unit(tokens[1]));
      value.events = [
        chatChunk(model, [choice({ role: "assistant" })]),
        ...tokens.map((token, n) =>
          chatChunk(model, [
            choice({ [field]: token }, null, 0, probs([byToken[n]])),
          ]),
        ),
        chatChunk(model, [choice({}, "stop")]),
      ];
      // Sources checked 2026-12-18 · chat.logprobs
      // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
      yield* chatCases(
        "chat/logprobs/" + field + "-" + k,
        "chat.logprobs",
        value,
      );
    }
}

function* controls(): Plan {
  const efforts: Record<string, string[]> = {
    "gpt-5": ["minimal", "low", "medium", "high"],
    "gpt-5.4": ["none", "low", "medium", "high", "xhigh"],
    [astra]: ["low", "medium", "high", "xhigh", "max"],
  };
  for (const [model, levels] of Object.entries(efforts))
    for (const reasoning_effort of levels) {
      const reasoning = reasoning_effort === "none" ? 0 : 67;
      const output = 9 + reasoning;
      // Sources checked 2026-12-18 · chat.reason chat.usage
      // https://developers.openai.com/api/docs/guides/reasoning
      // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
      // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
      yield* chatCases(
        "chat/reason/" + model + "/" + reasoning_effort,
        "chat.reason chat.usage",
        chat(
          chatInput(
            question,
            { reasoning_effort, verbosity: reasoning ? "low" : "medium" },
            model,
          ),
          ["East", " quay."],
          {
            usage: {
              prompt_tokens: 33,
              completion_tokens: output,
              total_tokens: 33 + output,
              completion_tokens_details: { reasoning_tokens: reasoning },
            },
          },
        ),
        {},
        chatAPI,
        model === "gpt-5" ? "Historical GPT-5 effort profile." : undefined,
      );
    }
  // Sources checked 2026-12-18 · chat.reason
  // https://developers.openai.com/api/docs/guides/reasoning
  // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
  yield* chatCases(
    "chat/verbosity/high",
    "chat.reason",
    chat(chatInput(question, { verbosity: "high" }, "gpt-5.4")),
  );
  for (const model of [
    astra,
    "gpt-6-astra",
    "gpt-6.1-sol",
    "gpt-6.2-astra",
    "gpt-6.2-sol",
  ]) {
    // Sources checked 2026-12-18 · chat.reason chat.errors
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/reason/no-none/" + model,
      "chat.reason chat.errors",
      chatInput(question, { reasoning_effort: "none" }, model),
      "reasoning_effort",
      "This model requires reasoning.",
    );
  }
  for (const model of [astra, "gpt-6.1-sol"]) {
    // Sources checked 2026-12-18 · chat.reason chat.errors
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/reason/no-minimal/" + model,
      "chat.reason chat.errors",
      chatInput(question, { reasoning_effort: "minimal" }, model),
      "reasoning_effort",
      "Unsupported effort.",
    );
  }
  yield* controlsNoTools();
}

function* controlsNoTools(): Plan {
  for (const model of [
    "gpt-6-astra",
    "gpt-6.1-sol",
    "gpt-6.2-astra",
    "gpt-6.2-sol",
  ]) {
    // Sources checked 2026-12-18 · chat.reason chat.errors
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/reason/no-tools/" + model,
      "chat.reason chat.errors",
      chatInput(
        question,
        { tools: [{ type: "function", function: { name: "time" } }] },
        model,
      ),
      "tools",
      "Function tools require Responses for this model.",
    );
  }
  for (const model of [astra, "gpt-6-luna"])
    // Sources checked 2026-12-18 · chat.sampling chat.errors
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/no-stop/" + model,
      "chat.sampling chat.errors",
      chatInput(question, { stop: "X" }, model),
      "stop",
      "Stop sequences are unsupported.",
    );
  for (const p of ["temperature", "top_p", "logprobs", "top_logprobs"]) {
    // Sources checked 2026-12-18 · chat.reason chat.errors
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/reason/reject-" + p,
      "chat.reason chat.errors",
      chatInput(question, { [p]: p === "logprobs" ? true : 1 }, "gpt-6.2-sol"),
      p,
      "Omit this parameter.",
    );
  }
  const prompt = "Keep JSON output. Name a ferry.";
  const schema = {
    type: "object",
    properties: { z: { type: "string" }, n: { type: ["number", "null"] } },
    required: ["z", "n"],
    additionalProperties: false,
  };
  for (const format of [
    { type: "text" },
    { type: "json_object" },
    ...[true, false].map((strict) => ({
      type: "json_schema",
      json_schema: {
        name: "pier",
        description: "A direction and a count",
        strict,
        schema,
      },
    })),
  ]) {
    const tag =
      "json_schema" in format
        ? "schema-" + format.json_schema!.strict
        : format.type;
    const body = chatInput(prompt, { response_format: format });
    // Sources checked 2026-12-18 · chat.format
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases(
      "chat/format/" + tag,
      "chat.format",
      chat(body, ['{"z":"N",', '"n":null}']),
    );
    if (tag === "schema-true") {
      const chunks = ["I cannot", " identify that."];
      // Sources checked 2026-12-18 · chat.format
      // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
      yield* chatCases(
        "chat/schema-refusal",
        "chat.format",
        chat(body, [], {
          message: {
            role: "assistant",
            content: null,
            refusal: chunks.join(""),
          },
          deltas: chunks.map((refusal) => ({ refusal })),
          gate: live(
            signal("I cannot", "refusal"),
            signal("identify", "refusal"),
          ),
        }),
      );
    }
  }
}

function* prediction(): Plan {
  for (const model of ["gpt-4o", "gpt-4o-mini", "gpt-4.1", "gpt-4.1-mini"]) {
    for (const blocks of [false, true]) {
      const content = blocks
        ? [
            { type: "text", text: "North " },
            { type: "text", text: "dock" },
          ]
        : "North dock";
      // Sources checked 2026-12-18 · chat.prediction chat.usage
      // https://developers.openai.com/api/docs/guides/predicted-outputs
      // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
      yield* chatCases(
        "chat/prediction/" + model + (blocks ? "/parts" : "/string"),
        "chat.prediction chat.usage",
        chat(
          chatInput(
            "Change dock to pier.",
            { prediction: { type: "content", content } },
            model,
          ),
          ["North", " pier"],
          {
            usage: {
              prompt_tokens: 28,
              completion_tokens: 12,
              total_tokens: 40,
              completion_tokens_details: {
                accepted_prediction_tokens: 5,
                rejected_prediction_tokens: 2,
                reasoning_tokens: 0,
              },
            },
          },
        ),
      );
    }
  }
  for (const [param, value] of Object.entries({
    n: 2,
    max_completion_tokens: 120,
    logprobs: true,
    presence_penalty: 0.5,
    frequency_penalty: 1,
    tools: [{ type: "function", function: { name: "time" } }],
    modalities: ["text", "audio"],
  }))
    // Sources checked 2026-12-18 · chat.prediction chat.errors
    // https://developers.openai.com/api/docs/guides/predicted-outputs
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* badChat(
      "chat/prediction/reject-" + param,
      "chat.prediction chat.errors",
      chatInput("Change a noun.", {
        prediction: { type: "content", content: "Dock" },
        [param]: value,
        ...(param === "modalities"
          ? { audio: { format: "pcm16", voice: "alloy" } }
          : {}),
      }),
      param,
      "Incompatible with predicted output.",
    );
}

function* cache(): Plan {
  for (const retention of ["in_memory", "24h", null]) {
    // Sources checked 2026-12-18 · chat.cache
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases(
      "chat/legacy-cache/" + retention,
      "chat.cache",
      chat(
        chatInput(
          "Ferry schedule. ".repeat(900),
          {
            prompt_cache_key: "session_cache:alpha",
            prompt_cache_retention: retention,
          },
          "gpt-5.4",
        ),
      ),
    );
  }
  for (const mode of ["implicit", "explicit"])
    for (const count of [0, 1, 4, 5]) {
      const pieces = Array.from({ length: count }, (_, n) => ({
        type: "text",
        text: ("Schedule " + n + ". ").repeat(300),
        prompt_cache_breakpoint: {
          mode: "explicit",
          ...(n % 2 ? { ttl: "30m" } : {}),
        },
      }));
      const body = {
        model: "gpt-6.2-sol",
        prompt_cache_options: { mode, ttl: "30m" },
        prompt_cache_key: "weekly-table",
        messages: [
          {
            role: "developer",
            content: [
              { type: "text", text: "Keep names. ".repeat(600) },
              ...pieces,
            ],
          },
          { role: "user", content: question },
        ],
      };
      const counts =
        mode === "explicit" && !count
          ? { cached_tokens: 0, cache_write_tokens: 0 }
          : { cached_tokens: 1536, cache_write_tokens: 512 };
      // Sources checked 2026-12-18 · chat.cache chat.usage
      // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
      yield* chatCases(
        "chat/cache/" + mode + "-" + count,
        "chat.cache chat.usage",
        chat(body, ["South", " pier."], {
          usage: {
            prompt_tokens: 7168,
            completion_tokens: 41,
            total_tokens: 7209,
            prompt_tokens_details: counts,
            completion_tokens_details: { reasoning_tokens: 28 },
          },
        }),
      );
    }
  // Sources checked 2026-12-18 · chat.cache chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* badChat(
    "chat/cache/long-top-level",
    "chat.cache chat.errors",
    chatInput(
      question,
      { prompt_cache_options: { ttl: "12h" } },
      "gpt-6.2-sol",
    ),
    "prompt_cache_options.ttl",
    "This Chat retention value is unsupported.",
  );
  // Sources checked 2026-12-18 · chat.cache
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  yield* chatCases(
    "chat/cache/part-schema",
    "chat.cache",
    chat(
      chatInput(
        [
          {
            type: "text",
            text: "Cached heading",
            prompt_cache_breakpoint: { mode: "explicit", ttl: "12h" },
          },
          { type: "text", text: question },
        ],
        {},
        "gpt-6.2-sol",
      ),
    ),
    {},
    chatAPI,
    "Schema-only part TTL from openai-node 7.77.0. The Chat request-level TTL is a separate field.",
  );
}

function* moderate(): Plan {
  for (const kind of ["scores", "block", "error"] as const) {
    const moderationResult = {
      input: scores(false),
      output: kind === "error" ? scoreError : scores(kind === "block"),
    };
    const body = chatInput(question, {
      moderation: moderation("score", kind === "block" ? "block" : "score"),
    });
    const value = chat(body, ["A partial", " answer."], {
      finish: kind === "block" ? "content_filter" : "stop",
      complete: { moderation: moderationResult },
    });
    value.events[value.events.length - 1] = chatChunk(model, [], {
      moderation: moderationResult,
      usage: value.result.usage,
    });
    // Sources checked 2026-12-18 · chat.moderation
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    yield* chatCases("chat/moderation/" + kind, "chat.moderation", value);
  }
  // Sources checked 2026-12-18 · chat.moderation chat.errors
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
  // https://developers.openai.com/api/docs/guides/error-codes
  yield* rejected(
    "chat/moderation/input",
    "chat.moderation chat.errors",
    chatAPI,
    chatInput("Use the blocked fixture.", {
      moderation: moderation("block", "score"),
    }),
    {
      message: "The input was blocked.",
      code: "content_filter",
      param: "messages",
    },
  );
}

function* search(): Plan {
  for (const search_context_size of ["low", "medium", "high"]) {
    const title = "North terminal";
    const annotation = {
      type: "url_citation",
      url_citation: {
        start_index: 3,
        end_index: 5,
        url: "https://example.invalid/sailings?q=%E5%8C%97#day",
        title,
      },
    };
    const body = chatInput(
      "Which pier? Include a source.",
      {
        web_search_options: {
          search_context_size,
          user_location: {
            type: "approximate",
            approximate: {
              country: "TW",
              city: "Taipei",
              region: "Taipei",
              timezone: "Asia/Taipei",
            },
          },
        },
      },
      "gpt-5-search-api",
    );
    const text = "北岸 [1].";
    // Sources checked 2026-12-18 · chat.search
    // https://developers.openai.com/api/docs/guides/tools-web-search
    yield* chatCases(
      "chat/search/" + search_context_size,
      "chat.search",
      chat(body, [], {
        gate: live("北", "[1]"),
        message: {
          role: "assistant",
          content: text,
          refusal: null,
          annotations: [annotation],
        },
        deltas: [
          { content: "北岸 " },
          { content: "[1]." },
          ...(search_context_size === "high"
            ? [{ annotations: [annotation] }]
            : []),
        ],
      }),
      {},
      chatAPI,
      search_context_size === "high"
        ? "The final delta.annotations field probes an extension outside the Chat chunk schema."
        : undefined,
    );
  }
}

function* streamProfiles(): Plan {
  for (const include of [true, false, undefined])
    for (const obscure of [true, false]) {
      const body = chatInput(question);
      const options = {
        ...(include === undefined ? {} : { include_usage: include }),
        include_obfuscation: obscure,
      };
      const value = chat(body, ["é💡", " second payload."], {
        include: include === true,
        streamOptions: options,
        fragment: true,
      });
      const meta = include ? { usage: null } : {};
      const events = [
        value.events[0],
        chatChunk(model, [choice({})], meta),
        ...value.events.slice(1),
      ];
      const frames = [
        comment("warming"),
        ...events.map((e, i) =>
          data({
            ...e,
            ...(obscure ? { obfuscation: "padding" + i } : {}),
          }),
        ),
        done,
      ];
      frames.splice(3, 0, comment("alive"));
      // Sources checked 2026-12-18 · chat.stream live.gate live.content live.batching
      // https://developers.openai.com/api/reference/resources/chat/subresources/completions/streaming-events
      // https://html.spec.whatwg.org/multipage/server-sent-events.html
      // https://developers.openai.com/api/docs/guides/websocket-mode
      // https://aistudio.google.com/api-reference/generate-content
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      // https://platform.claude.com/docs/en/build-with-claude/streaming
      yield* variants(
        "chat/stream/" + String(include) + "-" + obscure,
        "chat.stream live.gate live.content live.batching",
        ["sse"] as const,
        route("chat_completion", model, { dialect: "openai" }),
        (mode) => {
          const client = generationRequest(mode, chatAPI, value);
          return same(
            client,
            stream("sse", frames, { fragment: true }),
            value.gate,
          );
        },
      );
    }
  const quiet = chat(chatInput(question), ["open", " close"], {
    include: false,
  });
  // Sources checked 2026-12-18 · chat.stream
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/streaming-events
  yield* variants(
    "chat/stream/omitted",
    "chat.stream",
    ["sse"] as const,
    route("chat_completion", model),
    (mode) => nativeGeneration(mode, chatAPI, quiet),
  );
}

function* errors(): Plan {
  for (const [status, type, code] of [
    [400, "invalid_request_error", "context_length_exceeded"],
    [401, "invalid_request_error", "invalid_api_key"],
    [403, "permission_error", "permission_denied"],
    [404, "invalid_request_error", "model_not_found"],
    [429, "insufficient_quota", "credit_balance_exhausted"],
    [429, "insufficient_quota", "project_spend_limit_exceeded"],
    [429, "insufficient_quota", "organization_spend_limit_exceeded"],
    [429, "insufficient_quota", "api_key_spend_limit_exceeded"],
    [429, "insufficient_quota", "organization_usage_limit_exceeded"],
    [429, "rate_limit_error", "slow_down"],
    [429, "rate_limit_error", "rate_limit_exceeded"],
    [500, "server_error", null],
    [503, "service_unavailable_error", "server_is_overloaded"],
  ] as const) {
    const retry = type === "rate_limit_error" || status === 503;
    // Sources checked 2026-12-18 · chat.errors
    // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
    // https://developers.openai.com/api/docs/guides/error-codes
    yield* rejected(
      "chat/error/" + (code ?? status),
      "chat.errors",
      chatAPI,
      chatInput(question),
      {
        message: "Test diagnostic " + status + " — 保留",
        code,
        status,
        type,
        param: status === 400 ? "messages[0]" : null,
        headers: {
          "x-request-id": "req_7om",
          ...(retry ? { "retry-after": "12" } : {}),
        },
      },
      { modes: both },
    );
  }
}

function* stored(): Plan {
  const id = "chatcmpl_saved884";
  const path = "/v1/chat/completions";
  const saved = path + "/" + id;
  const metadata = { route: "north", version: "1" };
  const wire = chat(
    chatInput(question, { store: true, metadata }),
    ["North", " dock"],
    {
      id,
      complete: { metadata },
    },
  );
  const update = { metadata: { route: "south" } };
  const updated = { ...wire.result, ...update };
  const page = {
    object: "list",
    data: [updated],
    first_id: id,
    last_id: id,
    has_more: false,
  };
  const get = (path: string) => request(path, undefined, { method: "GET" });
  // Sources checked 2026-12-18 · chat.stored
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/list
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/update
  // https://developers.openai.com/api/reference/resources/chat/subresources/completions/subresources/messages/methods/list
  yield dialogue(
    "chat/stored/lifecycle",
    "chat.stored",
    "json",
    route("chat_completion", model),
    [
      nativeGeneration("json", chatAPI, wire),
      same(get(saved), json(wire.result)),
      same(request(saved, update), json(updated)),
      same(
        get(
          path +
            "?order=desc&after=chatcmpl_prev&limit=2&metadata%5Broute%5D=south&model=" +
            model,
        ),
        json(page),
      ),
      same(
        get(saved + "/messages?after=msg_prev&order=asc&limit=1"),
        json({
          object: "list",
          first_id: "msg_stored2",
          last_id: "msg_stored2",
          has_more: false,
          data: [
            {
              id: "msg_stored2",
              role: "assistant",
              content: "North dock",
              content_parts: null,
              name: null,
            },
          ],
        }),
      ),
      same(
        request(saved, undefined, { method: "DELETE" }),
        json({ object: "chat.completion.deleted", id, deleted: true }),
      ),
      same(
        get(saved),
        openaiError(
          "json",
          "Stored completion not found.",
          null,
          "not_found",
          404,
        ),
      ),
    ],
  );
}

export function* openai(): Plan {
  yield* base();
  yield* tokenScores();
  yield* controls();
  yield* prediction();
  yield* cache();
  yield* moderate();
  yield* search();
  yield* streamProfiles();
  yield* errors();
  yield* stored();
}
