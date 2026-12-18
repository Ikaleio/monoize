import { both, json, live, request, type Obj } from "../contract";
import {
  generationReply,
  generationRequest,
  providerRequest,
  route,
  same,
  variants,
  type Plan,
} from "../examples";
import { chat, chatChunk, choice, functionCall } from "../fixtures/chat";
import { imageURI, pdfURI, wave } from "../fixtures/media";
import {
  badVendor,
  functionTurn,
  thoughts,
  tool,
  user,
  vendor,
  vendorQuestion,
  type Vendor,
} from "./vendors";

function* google(): Plan {
  const api: Vendor = {
    api: { family: "chat", upstreamPath: "/v1beta/openai/chat/completions" },
    target: { base: "/v1beta/openai" },
  };
  const cap = "chat.google";
  const model = "gemini-4-hydrogen";
  for (const [target, efforts] of [
    [model, ["minimal", "low", "medium", "high", "xhigh"]],
    ["gemini-4-neon", ["xhigh"]],
    ["gemini-3.1-flash-lite", ["minimal", "low", "medium", "high"]],
    ["gemini-2.5-flash-lite", ["none", "minimal", "low", "medium", "high"]],
  ] as const)
    for (const reasoning_effort of efforts) {
      const usage =
        reasoning_effort === "none"
          ? { prompt_tokens: 77, completion_tokens: 6, total_tokens: 83 }
          : {
              prompt_tokens: 77,
              completion_tokens: 39,
              total_tokens: 116,
              completion_tokens_details: { reasoning_tokens: 33 },
            };
      // Sources checked 2026-12-18 · chat.google
      // https://aistudio.google.com/docs/openai
      yield* vendor(
        "google/" + target + "-" + reasoning_effort,
        cap,
        chat(
          vendorQuestion(target, { reasoning_effort }),
          ["South", " stop."],
          { usage },
        ),
        api,
      );
    }
  const options = {
    thinking_config: { thinking_level: "high", include_thoughts: true },
  };
  // Sources checked 2026-12-18 · chat.google
  // https://aistudio.google.com/docs/openai
  yield* vendor(
    "google/config",
    cap,
    thoughts(
      vendorQuestion(
        model,
        {
          extra_body: { google: options },
        },
        [
          { type: "text", text: "Identify." },
          { type: "image_url", image_url: { url: imageURI } },
        ],
      ),
    ),
    {
      ...api,
      note: "[INFERENCE] The guide specifies thought display. The exact name reasoning_content is an extension probe.",
    },
  );
  // Sources checked 2026-12-18 · chat.google
  // https://aistudio.google.com/docs/openai
  yield* vendor(
    "google/content-cache",
    cap,
    chat(
      vendorQuestion("gemini-3.8-flash", {
        extra_body: { google: { cached_content: "cachedContents/08133" } },
      }),
      ["Cached", " data."],
      {
        usage: {
          prompt_tokens: 4201,
          completion_tokens: 43,
          total_tokens: 4244,
          prompt_tokens_details: { cached_tokens: 4096 },
          completion_tokens_details: { reasoning_tokens: 28 },
        },
      },
    ),
    api,
  );
  for (const [name, extra] of Object.entries({
    conflicting: {
      reasoning_effort: "medium",
      extra_body: { google: options },
    },
    disabled: { reasoning_effort: "none" },
    xhigh: { reasoning_effort: "xhigh" },
  }))
    // Sources checked 2026-12-18 · chat.google
    // https://aistudio.google.com/docs/openai
    yield* badVendor(
      "google/reject-" + name,
      cap,
      vendorQuestion(name === "xhigh" ? "gemini-3.1-flash-lite" : model, extra),
      "Invalid effort or duplicated thinking controls.",
      "reasoning_effort",
      api,
    );
  yield* googleStepSignatures(api, model);
}

function* googleStepSignatures(api: Vendor, model: string): Plan {
  const make = (id: string, city: string, signature?: string) => ({
    ...functionCall(id, "departure", JSON.stringify({ city })),
    ...(signature
      ? { extra_content: { google: { thought_signature: signature } } }
      : {}),
  });
  const result = (id: string, content: string) => ({
    role: "tool",
    tool_call_id: id,
    content,
  });
  const a = make("call_a", "Taipei", "c2lnLWFwcGxl");
  const b = make("call_b", "Hsinchu");
  const c = make("call_c", "Tainan", "c2lnLW9yYW5nZQ==");
  const d = make("call_d", "Taichung", "c2lnLWNpdHk=");
  const input = {
    model,
    tools: [tool],
    messages: [
      user,
      { role: "assistant", content: null, tool_calls: [a, b] },
      result("call_a", '{"time":"09:35"}'),
      result("call_b", '{"time":"10:12"}'),
      { role: "assistant", content: null, tool_calls: [c] },
      result("call_c", '{"time":"12:46"}'),
    ],
  };
  const value = chat(input, [], {
    finish: "tool_calls",
    message: { role: "assistant", content: "One more.", tool_calls: [d] },
    deltas: [{ content: "One more." }, { tool_calls: [{ ...d, index: 0 }] }],
    gate: live("One more", { kind: "arguments", value: "Taichung" }),
  });
  // Sources checked 2026-12-18 · chat.google.signature
  // https://docs.cloud.google.com/gemini/platform/models/capabilities/thinking/thought-signatures
  yield* vendor("google/step-signatures", "chat.google.signature", value, api);
  const parallel = {
    ...input,
    messages: [user],
    extra_body: { google: { thinking_config: { include_thoughts: false } } },
  };
  const parallelReply = chat(parallel, [], {
    message: { role: "assistant", content: null, tool_calls: [a, b] },
    finish: "tool_calls",
    deltas: [
      { tool_calls: [{ ...a, index: 0 }] },
      { tool_calls: [{ ...b, index: 1 }] },
    ],
    gate: live(
      { kind: "arguments", value: "Taipei", index: 0 },
      { kind: "arguments", value: "Hsinchu", index: 1 },
    ),
  });
  // Sources checked 2026-12-18 · chat.google.signature
  // https://docs.cloud.google.com/gemini/platform/models/capabilities/thinking/thought-signatures
  yield* vendor(
    "google/parallel-signatures",
    "chat.google.signature",
    parallelReply,
    api,
  );
  // Sources checked 2026-12-18 · chat.google.signature
  // https://docs.cloud.google.com/gemini/platform/models/capabilities/thinking/thought-signatures
  yield* badVendor(
    "google/signature-on-second-only",
    "chat.google.signature",
    {
      ...input,
      messages: [
        user,
        { role: "assistant", content: null, tool_calls: [b, a] },
        result("call_b", "ok"),
        result("call_a", "ok"),
      ],
    },
    "Missing first signature.",
    "messages[1].tool_calls[0]",
    api,
  );
  // Sources checked 2026-12-18 · chat.google.signature
  // https://docs.cloud.google.com/gemini/platform/models/capabilities/thinking/thought-signatures
  yield* badVendor(
    "google/missing-signature",
    "chat.google.signature",
    {
      ...input,
      messages: [
        user,
        { role: "assistant", content: null, tool_calls: [b] },
        result("call_b", "none"),
      ],
    },
    "The first function call is missing a thought signature.",
    "messages[1].tool_calls[0]",
    api,
  );
}

function* claude(): Plan {
  const model = "claude-opus-4-7";
  const cap = "chat.claude";
  const usage = { prompt_tokens: 29, completion_tokens: 9, total_tokens: 38 };
  const headers = { "anthropic-workspace-id": "wrkspc_01fixture" };
  const replyHeaders = {
    "x-ratelimit-requests": "50",
    "x-ratelimit-tokens": "120000",
    "x-ratelimit-remaining-requests": "48",
    "x-ratelimit-remaining-tokens": "102032",
    "x-ratelimit-reset-requests": "1s",
    "x-ratelimit-reset-tokens": "4s",
  };
  for (const target of ["claude-sonnet-4-6", model, "claude-opus-5-5"]) {
    const input = vendorQuestion(target, {
      thinking: { type: "enabled", budget_tokens: 2048 },
      max_tokens: 4096,
    });
    // Sources checked 2026-12-18 · chat.claude
    // https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk
    yield* vendor(
      "claude/thinking-" + target,
      cap,
      chat(input, ["Platform", " nine."], { headers, replyHeaders, usage }),
    );
  }
  const format = {
    type: "json_schema",
    json_schema: {
      name: "platform",
      strict: true,
      schema: {
        type: "object",
        properties: { name: { type: "string" } },
        required: ["name"],
        additionalProperties: false,
      },
    },
  };
  // Sources checked 2026-12-18 · chat.claude
  // https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk
  yield* vendor(
    "claude/structure",
    cap,
    chat(
      {
        model,
        response_format: format,
        n: 1,
        reasoning_effort: "high",
        messages: [
          { role: "system", content: "Choose." },
          user,
          { role: "assistant", content: "Next?" },
          { role: "developer", content: "Keep the short name." },
          user,
        ],
      },
      ['{"name":', '"lake"}'],
      { usage },
    ),
  );
  // Sources checked 2026-12-18 · chat.claude
  // https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk
  yield* vendor(
    "claude/strict-tool",
    cap,
    functionTurn(
      vendorQuestion("claude-sonnet-4-6", {
        tools: [{ ...tool, function: { ...tool.function, strict: true } }],
        tool_choice: "auto",
      }),
      { usage },
    ),
  );
  for (const [name, extra] of Object.entries({
    adaptive: { thinking: { type: "adaptive" } },
    noBudget: { thinking: { type: "enabled" } },
    json: { response_format: { type: "json_object" } },
    text: { response_format: { type: "text" } },
    loose: {
      response_format: {
        ...format,
        json_schema: { ...format.json_schema, strict: false },
      },
    },
    choices: { n: 2 },
    sampling: { temperature: 0.2 },
    nucleus: { top_p: 0.7 },
  }))
    // Sources checked 2026-12-18 · chat.claude
    // https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk
    yield* badVendor(
      "claude/reject-" + name,
      cap,
      vendorQuestion(model, extra),
      "Unsupported Claude compatibility option.",
      Object.keys(extra)[0],
    );
  for (const part of [
    { type: "input_audio", input_audio: { format: "wav", data: wave() } },
    { type: "file", file: { file_data: pdfURI, filename: "map.pdf" } },
  ])
    // Sources checked 2026-12-18 · chat.claude
    // https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk
    yield* badVendor(
      "claude/reject-" + part.type,
      cap,
      vendorQuestion(model, {}, [part, { type: "text", text: "Read." }]),
      "Unsupported input type.",
      "messages[0].content[0]",
    );
}

function* vllm(): Plan {
  const model = "Qwen/Qwen3-8B";
  const options = {
    chat_template_kwargs: { enable_thinking: false },
    return_token_ids: true,
    stop_token_ids: [151645, 151643],
    skip_special_tokens: false,
    prompt_logprobs: 1,
    structured_outputs: { choice: ["positive", "negative"] },
    top_k: 15,
    min_p: 0.1,
    repetition_penalty: 1.07,
  };
  const prompt_token_ids = [151644, 872, 11194];
  const prompt_logprobs = [
    null,
    { "872": { logprob: -0.005, rank: 1, decoded_token: "user" } },
    { "11194": { logprob: -0.415, rank: 1, decoded_token: "sun" } },
  ];
  const wire = chat(vendorQuestion(model, options, "sun"), ["pos", "itive"], {
    complete: { prompt_token_ids, prompt_logprobs },
    usage: { prompt_tokens: 3, completion_tokens: 2, total_tokens: 5 },
  });
  (wire.result.choices as Obj[])[0].token_ids = [981, 784];
  wire.events[0] = { ...wire.events[0], prompt_token_ids, prompt_logprobs };
  for (const [i, id] of [981, 784].entries())
    (wire.events[1 + i].choices as Obj[])[0].token_ids = [id];
  // Sources checked 2026-12-18 · chat.vllm
  // https://docs.vllm.ai/en/latest/serving/online_serving/openai_compatible_server/
  yield* vendor("vllm/token-ids", "chat.vllm", wire, { modes: ["json"] });
  const { prompt_logprobs: _p, ...streamBody } = wire.body;
  const { prompt_logprobs: _p0, ...streamStart } = wire.events[0];
  // Sources checked 2026-12-18 · chat.vllm
  // https://docs.vllm.ai/en/latest/serving/online_serving/openai_compatible_server/
  yield* vendor(
    "vllm/token-ids",
    "chat.vllm",
    {
      ...wire,
      body: streamBody,
      events: [streamStart, ...wire.events.slice(1)],
    },
    { modes: ["sse"] },
  );
  // Sources checked 2026-12-18 · chat.vllm
  // https://docs.vllm.ai/en/latest/serving/online_serving/openai_compatible_server/
  yield* badVendor(
    "vllm/stream-prompt-probs",
    "chat.vllm",
    wire.body,
    "Streaming cannot return prompt logprobs.",
    "prompt_logprobs",
    { modes: ["sse"] },
  );
  // Sources checked 2026-12-18 · chat.vllm
  // https://docs.vllm.ai/en/latest/serving/online_serving/openai_compatible_server/
  yield* vendor(
    "vllm/template",
    "chat.vllm",
    thoughts(
      vendorQuestion(model, {
        chat_template_kwargs: { enable_thinking: true, add_vision_id: false },
      }),
      "reasoning",
    ),
  );
}

const clocks = {
  queue_time: 0.001,
  prompt_time: 0.005,
  completion_time: 0.017,
  total_time: 0.023,
  created: 1_798_000_120.125,
};

function* cerebras(): Plan {
  const model = "gpt-oss-120b";
  const short = vendorQuestion("qwen-3.8-27b", { reasoning_effort: "none" });
  const normal = chat(short, ["Hello", " there."], { include: false });
  normal.events = [
    chatChunk(short.model, [choice({ role: "assistant", content: "Hello" })]),
    chatChunk(short.model, [choice({ content: " there." }, "stop")], {
      usage: normal.result.usage,
      time_info: clocks,
    }),
  ];
  // Sources checked 2026-12-18 · chat.cerebras
  // https://inference-docs.cerebras.ai/api-reference/chat-completions
  yield* vendor("cerebras/ordinary", "chat.cerebras", normal, {
    modes: ["sse"],
  });
  for (const reasoning_format of ["parsed", "hidden", "raw", "none"]) {
    const body = vendorQuestion(model, {
      reasoning_effort: "medium",
      reasoning_format,
    });
    const sample =
      reasoning_format === "raw"
        ? chat(body, ["<think>Read.", "</think>North."], {
            usage: {
              prompt_tokens: 29,
              completion_tokens: 17,
              total_tokens: 46,
              completion_tokens_details: { reasoning_tokens: 8 },
            },
          })
        : reasoning_format === "hidden"
          ? chat(body, ["Train", " north."], {
              usage: {
                prompt_tokens: 29,
                completion_tokens: 19,
                completion_tokens_details: { reasoning_tokens: 10 },
                total_tokens: 48,
              },
            })
          : thoughts(body, "reasoning");
    sample.result.time_info = clocks;
    sample.events[sample.events.length - 1] = {
      ...sample.events.at(-1),
      time_info: clocks,
    };
    // Sources checked 2026-12-18 · chat.cerebras
    // https://inference-docs.cerebras.ai/api-reference/chat-completions
    yield* vendor(
      "cerebras/format-" + reasoning_format,
      "chat.cerebras",
      sample,
    );
  }
  yield* cerebrasClear();
  // MessagePack fixmap(3), fixstr keys, one fixarray with a two-key message and a Boolean stream selector.
  for (const encoding of ["gzip", undefined] as const) {
    // Sources checked 2026-12-18 · chat.cerebras.binary
    // https://inference-docs.cerebras.ai/api-reference/chat-completions
    yield* variants(
      "chat/cerebras/msgpack-" + (encoding ?? "identity"),
      "chat.cerebras.binary",
      both,
      route("chat_completion", model, { dialect: "generic" }),
      (mode) => {
        const s = (text: string) => [
          0xa0 + Buffer.byteLength(text),
          ...Buffer.from(text),
        ];
        const bytes = Buffer.from([
          0x83,
          ...s("model"),
          ...s(model),
          ...s("messages"),
          0x91,
          0x82,
          ...s("role"),
          ...s("user"),
          ...s("content"),
          ...s("Which train?"),
          ...s("stream"),
          mode === "json" ? 0xc2 : 0xc3,
        ]);
        const value = chat(
          vendorQuestion(model, {}, "Which train?"),
          ["Blue", " line."],
          { include: false },
        );
        return same(
          request("/v1/chat/completions", undefined, {
            bytes: bytes.toString("base64"),
            encoding,
            headers: { "content-type": "application/vnd.msgpack" },
          }),
          generationReply(mode, { family: "chat" }, value),
          mode === "json" ? undefined : value.gate,
        );
      },
    );
  }
}

function* cerebrasClear(): Plan {
  for (const clear_thinking of [false, true]) {
    const body = {
      model: "qwen-3.8-27b",
      clear_thinking,
      reasoning_format: "parsed",
      reasoning_effort: "high",
      logprobs: true,
      top_logprobs: 1,
      messages: [
        user,
        { role: "assistant", reasoning: "Read the board.", content: "Wait." },
        user,
      ],
    };
    const value = thoughts(body, "reasoning", {
      complete: { time_info: clocks },
    });
    const token = (token: string) => ({
      token,
      bytes: [...Buffer.from(token)],
      logprob: -0.05,
      top_logprobs: [],
    });
    const reasoning_logprobs = {
      content: [token("Compare"), token(" local times.")],
    };
    const logprobs = { content: [token("First"), token(" train.")] };
    const item = (value.result.choices as Obj[])[0];
    item.reasoning_logprobs = reasoning_logprobs;
    item.logprobs = logprobs;
    for (const n of [0, 1]) {
      (value.events[n + 1].choices as Obj[])[0].reasoning_logprobs = {
        content: [reasoning_logprobs.content[n]],
      };
      (value.events[n + 3].choices as Obj[])[0].logprobs = {
        content: [logprobs.content[n]],
      };
    }
    value.events[value.events.length - 1] = {
      ...value.events.at(-1),
      time_info: clocks,
    };
    // Sources checked 2026-12-18 · chat.cerebras
    // https://inference-docs.cerebras.ai/api-reference/chat-completions
    yield* vendor("cerebras/clear-" + clear_thinking, "chat.cerebras", value, {
      api: { family: "chat", encoding: "gzip" },
    });
  }
}

function* perplexity(): Plan {
  const legacy: Vendor = {
    api: { family: "chat", upstreamPath: "/chat/completions" },
    note: "Historical Sonar wire profile, separate from the Orchestrator surface.",
  };
  const cap = "chat.perplexity";
  const model = "sonar-pro";
  const body = vendorQuestion(
    model,
    {
      search_domain_filter: ["rail.invalid"],
      search_recency_filter: "month",
      search_mode: "web",
      return_images: true,
      num_search_results: 2,
    },
    "When is the last train?",
  );
  const references = {
    citations: ["https://rail.invalid/today", "https://rail.invalid/info"],
    search_results: [
      {
        title: "Today",
        url: "https://rail.invalid/today",
        snippet: "Last at 10.",
        date: "2026-12-07",
      },
      {
        title: "Guide",
        url: "https://rail.invalid/info",
        snippet: "Gate 1.",
        last_updated: "2026-12-02",
      },
    ],
    images: [
      {
        image_url: "https://rail.invalid/map.jpg",
        origin_url: "https://rail.invalid/today",
        height: 512,
        width: 512,
      },
    ],
  };
  const pieces = ["At 10 [1]", ", gate 1 [2]."];
  const value = chat(body, pieces, { complete: references, include: false });
  value.events = [
    chatChunk(model, [choice({ role: "assistant" })], references),
    ...pieces.map((content) => chatChunk(model, [choice({ content })])),
    chatChunk(model, [choice({}, "stop")], {
      ...references,
      usage: value.result.usage,
    }),
  ];
  // Sources checked 2026-12-18 · chat.perplexity
  // https://docs.perplexity.ai/docs/agent-api/migrate-from-sonar/how-to
  yield* vendor("perplexity/sonar", cap, value, legacy);
  const api = { family: "chat" as const, base: "/orchestrator" };
  const target = { base: "/orchestrator" };
  const primary = "perplexity/kimi-k3";
  const routing = {
    default_model: primary,
    reasoning_effort: "auto",
    routes: [
      { name: "rail", model: primary, description: "Requests about trains." },
    ],
  };
  const input = vendorQuestion("perplexity/auto", {
    routing,
    max_completion_tokens: 256,
  });
  // Sources checked 2026-12-18 · chat.perplexity
  // https://docs.perplexity.ai/docs/agent-api/migrate-from-sonar/how-to
  yield* vendor(
    "perplexity/orchestrator",
    cap,
    chat(input, ["Blue", " train."], { model: primary }),
    {
      api,
      target,
    },
  );
  for (const [tag, extra] of Object.entries({
    route: { routing },
    old: { web_search_options: {} },
    unsupported: { seed: 0 },
  })) {
    const request = vendorQuestion(primary, extra);
    // Sources checked 2026-12-18 · chat.perplexity
    // https://docs.perplexity.ai/docs/agent-api/migrate-from-sonar/how-to
    yield* variants(
      "chat/perplexity/reject-" + tag,
      cap,
      both,
      route("chat_completion", primary, target),
      (mode) => {
        const client = generationRequest(mode, api, { body: request });
        return same(
          client,
          json(
            {
              error: {
                message: "Unsupported parameter.",
                type: "invalid_request_error",
                param: Object.keys(extra)[0],
                code: "unsupported_parameter",
              },
            },
            400,
          ),
          mode === "json" ? undefined : { control: "rejected" },
          providerRequest(client, api),
        );
      },
    );
  }
}

export function* compatibility(): Plan {
  yield* google();
  yield* claude();
  yield* vllm();
  yield* cerebras();
  yield* perplexity();
}
