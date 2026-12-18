import { json, live, request, signal, type Obj } from "../contract";
import { dialogue, route, same, type Generation, type Plan } from "../examples";
import { chat, chatChunk, choice, functionCall } from "../fixtures/chat";
import { imageURI, pdfURI } from "../fixtures/media";
import {
  badVendor,
  thoughts,
  tool,
  user,
  vendor,
  vendorQuestion,
  type Vendor,
} from "./vendors";

const summaryCount = {
  prompt_tokens: 31,
  completion_tokens: 44,
  total_tokens: 75,
  completion_tokens_details: { reasoning_tokens: 28 },
};

/** Some compatibility APIs attach usage to the finish chunk and have no stream_options. */
function onLast(input: Generation) {
  const events = input.events.filter((e) => (e.choices as Obj[]).length > 0);
  return {
    ...input,
    streamOptions: undefined,
    events: events.map(({ usage: _usage, ...chunk }, i) =>
      i + 1 === events.length ? { ...chunk, usage: input.result.usage } : chunk,
    ),
  };
}

function* mistral(): Plan {
  const model = "mistral-small-2603";
  const cap = "chat.mistral";
  const tools = "chat.mistral.tools";
  const text = (text: string) => ({ type: "text", text });
  const thinking = (s: string, closed: boolean, more: Obj = {}) => ({
    type: "thinking",
    thinking: [text(s)],
    closed,
    ...more,
  });
  const signature = "bWlzdHJhbC1zYW1wbGU=";
  const prior = {
    role: "assistant",
    content: [thinking("Check the table.", true, { signature }), text("North")],
  };
  const body = {
    model,
    reasoning_effort: "high",
    random_seed: 0,
    safe_prompt: true,
    messages: [user, prior, { role: "user", content: "And when?" }],
  };
  const start = thinking("Compare", false);
  const transition = thinking(" trains.", true, { signature: "bWlzdHJhbC0y" });
  const finished = thinking("Compare trains.", true, {
    signature: "bWlzdHJhbC0y",
  });
  const wire = chat(body, [], {
    usage: { prompt_tokens: 77, completion_tokens: 46, total_tokens: 123 },
    gate: live(signal("Compare", "reasoning"), "09:35"),
    message: { role: "assistant", content: [finished, text("Now, 09:35.")] },
    deltas: [
      { content: [start] },
      { content: [transition, text("Now, ")] },
      { content: "09:35." },
    ],
  });
  // Sources checked 2026-12-18 · chat.mistral
  // https://docs.mistral.ai/api/endpoint/chat
  // https://docs.mistral.ai/inference/conversations/reasoning
  yield* vendor("mistral/transition", cap, onLast(wire));
  // Sources checked 2026-12-18 · chat.mistral
  // https://docs.mistral.ai/api/endpoint/chat
  // https://docs.mistral.ai/inference/conversations/reasoning
  yield* vendor(
    "mistral/after-close",
    cap,
    onLast({ ...wire, gate: live("Now", "09:35") }),
  );
  // Sources checked 2026-12-18 · chat.mistral
  // https://docs.mistral.ai/api/endpoint/chat
  // https://docs.mistral.ai/inference/conversations/reasoning
  yield* vendor(
    "mistral/open-prefix",
    cap,
    onLast({
      ...wire,
      body: {
        ...body,
        messages: [
          user,
          {
            role: "assistant",
            content: [thinking("Start.", false)],
            prefix: true,
          },
        ],
      },
    }),
  );
  yield* mistralDocPrefix(model, cap, text);
  for (const level of ["low", "medium", "high"])
    // Sources checked 2026-12-18 · chat.mistral
    // https://docs.mistral.ai/api/endpoint/chat
    // https://docs.mistral.ai/inference/conversations/reasoning
    yield* vendor(
      "mistral/large-" + level,
      cap,
      onLast({
        ...wire,
        body: { ...body, model: "mistral-large-4-0", reasoning_effort: level },
        result: { ...wire.result, model: "mistral-large-4-0" },
        events: wire.events.map((event) => ({
          ...event,
          model: "mistral-large-4-0",
        })),
      }),
    );
  yield* mistralFunctions(tools);
  yield* mistralSource(tools, text);
}

function* mistralDocPrefix(
  model: string,
  cap: string,
  text: (text: string) => { type: string; text: string },
): Plan {
  const document = {
    type: "document_url",
    document_name: "ferry.pdf",
    document_url: pdfURI,
  };
  // Sources checked 2026-12-18 · chat.mistral
  // https://docs.mistral.ai/api/endpoint/chat
  // https://docs.mistral.ai/inference/conversations/reasoning
  yield* vendor(
    "mistral/doc-prefix",
    cap,
    onLast(
      chat(
        {
          model,
          random_seed: 7,
          reasoning_effort: "none",
          messages: [
            {
              role: "user",
              content: [
                document,
                text("First stop?"),
                { type: "image_url", image_url: imageURI },
              ],
            },
            { role: "assistant", content: "The next stop is", prefix: true },
          ],
        },
        [" on", " the coast."],
      ),
    ),
  );
}

function* mistralSource(
  tools: string,
  text: (text: string) => { type: string; text: string },
): Plan {
  const source = "00000000-0000-4000-a000-000000000017";
  const reference = { type: "reference", reference_ids: [1, 3] };
  for (const hosted of [
    {
      type: "document_library",
      library_ids: [source],
      tool_configuration: { include: ["search"], requires_confirmation: [] },
    },
    {
      type: "connector",
      connector_id: source,
      tool_configuration: {
        exclude: ["write"],
        requires_confirmation: ["read"],
      },
    },
  ]) {
    const body = vendorQuestion("mistral-large-latest", {
      tools: [hosted],
      tool_choice: "auto",
    });
    // Sources checked 2026-12-18 · chat.mistral.tools
    // https://docs.mistral.ai/api/endpoint/chat
    yield* vendor(
      "mistral/" + hosted.type,
      tools,
      onLast(
        chat(body, [], {
          message: {
            role: "assistant",
            content: [text("North"), reference, text(" pier.")],
          },
          deltas: [
            { content: [text("North")] },
            { content: [reference] },
            { content: [text(" pier.")] },
          ],
          gate: live("North", "pier"),
        }),
      ),
    );
  }
}

function* mistralFunctions(tools: string): Plan {
  const call = functionCall("A1b2C3d4E", "departure", '{"city":"Taipei"}');
  const toolsBody = {
    model: "mistral-large-latest",
    messages: [
      user,
      { role: "assistant", tool_calls: [call], content: null },
      {
        role: "tool",
        name: "departure",
        tool_call_id: call.id,
        content: "09:35",
      },
    ],
    tools: [tool],
    parallel_tool_calls: false,
    tool_choice: "auto",
    guardrails: [
      {
        block_on_error: true,
        moderation_llm_v1: {
          custom_category_thresholds: { violence_and_threats: 0.75 },
        },
      },
    ],
  };
  // Sources checked 2026-12-18 · chat.mistral.tools
  // https://docs.mistral.ai/api/endpoint/chat
  yield* vendor("mistral/functions", tools, onLast(chat(toolsBody)));
}

function* groq(): Plan {
  const cap = "chat.groq";
  const model = "qwen/qwen3.8-27b";
  const api: Vendor = {
    api: { family: "chat", base: "/openai" },
    target: { base: "/openai" },
  };
  for (const reasoning_format of ["parsed", "hidden", "raw"]) {
    const input = vendorQuestion(model, {
      reasoning_format,
      reasoning_effort: "high",
    });
    const value =
      reasoning_format === "parsed"
        ? thoughts(input, "reasoning")
        : reasoning_format === "raw"
          ? chat(input, ["<think>Compare", " routes.</think>", "North."], {
              usage: summaryCount,
            })
          : chat(input, ["Going", " north."], { usage: summaryCount });
    // Sources checked 2026-12-18 · chat.groq
    // https://console.groq.com/docs/reasoning
    yield* vendor("groq/format-" + reasoning_format, cap, value, api);
  }
  for (const effort of ["none", "default", "low", "medium", "high"]) {
    const input = vendorQuestion(model, {
      reasoning_effort: effort,
      reasoning_format: "parsed",
    });
    // Sources checked 2026-12-18 · chat.groq
    // https://console.groq.com/docs/reasoning
    yield* vendor(
      "groq/effort-" + effort,
      cap,
      effort === "default" || effort === "none"
        ? chat(input)
        : thoughts(input, "reasoning"),
      api,
    );
  }
  for (const include_reasoning of [false, true]) {
    const body = vendorQuestion("openai/gpt-oss-120b", {
      reasoning_effort: "medium",
      include_reasoning,
    });
    // Sources checked 2026-12-18 · chat.groq
    // https://console.groq.com/docs/reasoning
    yield* vendor(
      "groq/oss-" + include_reasoning,
      cap,
      include_reasoning
        ? thoughts(body, "reasoning")
        : chat(body, ["At", " noon."], { usage: summaryCount }),
      api,
    );
  }
  for (const [name, extra] of Object.entries({
    tools: { tools: [tool] },
    json: { response_format: { type: "json_object" } },
    exclusive: { include_reasoning: false },
  }))
    // Sources checked 2026-12-18 · chat.groq
    // https://console.groq.com/docs/reasoning
    yield* badVendor(
      "groq/reject-" + name,
      cap,
      vendorQuestion(
        model,
        { reasoning_format: "raw", ...extra },
        "Give one JSON object.",
      ),
      "Incompatible reasoning_format.",
      "reasoning_format",
      api,
    );
  for (const early of [false, true]) {
    const body = vendorQuestion(model, {
      reasoning_format: "parsed",
      reasoning_effort: "high",
      seed: 227,
    });
    const reply = thoughts(body, "reasoning", { include: false });
    const id = "req_groq_121";
    reply.events[0].x_groq = { id };
    reply.events[reply.events.length - 1].x_groq = {
      id,
      seed: 227,
      usage: reply.result.usage,
      ...(early ? { error: "Generation interrupted." } : {}),
    };
    // Sources checked 2026-12-18 · chat.groq
    // https://console.groq.com/docs/reasoning
    yield* vendor("groq/timing-" + early, cap, reply, {
      ...api,
      modes: ["sse"],
    });
  }
  // Sources checked 2026-12-18 · chat.groq
  // https://console.groq.com/docs/reasoning
  yield* badVendor(
    "groq/reject-oss-format",
    cap,
    vendorQuestion("openai/gpt-oss-20b", { reasoning_format: "raw" }),
    "Use include_reasoning.",
    "reasoning_format",
    api,
  );
}

function* ollama(): Plan {
  const cap = "chat.ollama";
  const model = "gpt-oss:20b";
  for (const [name, settings] of Object.entries({
    scalar: { reasoning_effort: "high" },
    structured: { reasoning: { effort: "medium" } },
    omitted: { reasoning: {}, reasoning_effort: "low" },
    conflict: { reasoning: { effort: "high" }, reasoning_effort: "low" },
  })) {
    const input = {
      model,
      messages: [
        user,
        {
          role: "assistant",
          content: "At noon.",
          reasoning: "Compare clocks.",
        },
        user,
      ],
      ...settings,
      max_completion_tokens: 640,
    };
    const usage = {
      prompt_tokens: 42,
      completion_tokens: 19,
      total_tokens: 61,
      prompt_tokens_details: { cached_tokens: 12 },
    };
    const timings = {
      prompt_n: 42,
      prompt_ms: 84,
      prompt_per_token_ms: 2,
      prompt_per_second: 500,
      predicted_n: 19,
      predicted_ms: 190,
      predicted_per_token_ms: 10,
      predicted_per_second: 100,
    };
    const meta = { system_fingerprint: "fp_ollama" };
    const value = thoughts(input, "reasoning", {
      common: meta,
      usage,
      complete: { timings },
    });
    value.result.choices = [
      {
        index: 0,
        finish_reason: "stop",
        message: {
          role: "assistant",
          reasoning: "Compare local times.",
          content: "First train.",
        },
      },
    ];
    const part = (delta: Obj, finish_reason: string | null = null) =>
      chatChunk(model, [{ delta, index: 0, finish_reason }], meta);
    value.events = [
      part({ role: "assistant", content: "", reasoning: "Compare" }),
      part({ reasoning: " local times." }),
      part({ content: "First" }),
      part({ content: " train." }),
      part({}, "stop"),
    ];
    if (name !== "omitted")
      value.events.push(chatChunk(model, [], { ...meta, usage, timings }));
    else value.streamOptions = undefined;
    // Sources checked 2026-12-18 · chat.ollama
    // https://docs.ollama.com/api/openai-chat-completions
    yield* vendor("ollama/" + name, cap, value);
  }
}

const grok = "grok-4.7";
const grokCap = "chat.xai";

function xaiUsage(think: number, sources = 0) {
  return {
    prompt_tokens: 36,
    completion_tokens: 13,
    total_tokens: 49 + think,
    cost_in_usd_ticks: 42106884,
    num_sources_used: sources,
    prompt_tokens_details: {
      audio_tokens: 0,
      cached_tokens: 5,
      image_tokens: 0,
      text_tokens: 36,
    },
    completion_tokens_details: {
      audio_tokens: 0,
      reasoning_tokens: think,
      accepted_prediction_tokens: 0,
      rejected_prediction_tokens: 0,
    },
    ...(sources
      ? {
          server_side_tool_usage_details: {
            code_interpreter_calls: 0,
            document_search_calls: 0,
            file_search_calls: 0,
            image_generation_calls: 0,
            mcp_calls: 0,
            web_search_calls: 1,
            x_search_calls: 1,
            x_posts_fetched: 4,
            x_users_fetched: 1,
          },
        }
      : {}),
  };
}

function* xai(): Plan {
  for (const model of ["grok-4.3", "grok-4.5", "grok-4.6", grok]) {
    const levels =
      model === "grok-4.3"
        ? ["low", "medium", "none"]
        : ["low", "medium", "high", "xhigh"];
    for (const reasoning_effort of levels) {
      const input = vendorQuestion(model, {
        reasoning_effort,
        max_completion_tokens: 30,
        service_tier: "fast",
      });
      const settings = {
        common: { service_tier: "priority", system_fingerprint: "fp_train" },
        usage: xaiUsage(reasoning_effort === "none" ? 0 : 94),
      };
      // Sources checked 2026-12-18 · chat.xai chat.xai.total
      // https://docs.grok.com/developers/rest-api-reference/inference/chat-completions
      yield* vendor(
        "xai/" + model + "-" + reasoning_effort,
        grokCap + " chat.xai.total",
        reasoning_effort === "none"
          ? chat(input, ["At", " noon."], settings)
          : thoughts(input, "reasoning_content", settings),
        {
          note: "Follow the provider's Chat example. The total includes reasoning in addition to visible completion tokens.",
        },
      );
    }
    if (model !== "grok-4.3")
      // Sources checked 2026-12-18 · chat.xai
      // https://docs.grok.com/developers/rest-api-reference/inference/chat-completions
      yield* badVendor(
        "xai/no-none-" + model,
        grokCap,
        vendorQuestion(model, { reasoning_effort: "none" }),
        "This model requires reasoning.",
        "reasoning_effort",
      );
  }
  for (const category of ["violence", "nsfw", "profanity"]) {
    const guidelines = [{ type: "policy", category, behavior: "decline" }];
    // Sources checked 2026-12-18 · chat.xai chat.xai.policy
    // https://docs.grok.com/developers/rest-api-reference/inference/chat-completions
    // https://docs.grok.com/developers/advanced-api-usage/custom-moderation-controls
    yield* vendor(
      "xai/policy-" + category,
      grokCap + " chat.xai.policy",
      chat(vendorQuestion(grok, { guidelines }), ["A train", " timetable."], {
        common: { service_tier: "default" },
        usage: xaiUsage(31),
      }),
    );
    // Sources checked 2026-12-18 · chat.xai.policy
    // https://docs.grok.com/developers/advanced-api-usage/custom-moderation-controls
    yield* badVendor(
      "xai/policy-stop-" + category,
      "chat.xai.policy",
      vendorQuestion(grok, { guidelines, stop: ["X"] }),
      "Stop is unavailable for this reasoning model.",
      "stop",
    );
  }
  for (const [tag, spec] of Object.entries({
    category: { type: "policy", category: "unknown", behavior: "decline" },
    behavior: { type: "policy", category: "profanity", behavior: "unknown" },
  }))
    // Sources checked 2026-12-18 · chat.xai.policy
    // https://docs.grok.com/developers/advanced-api-usage/custom-moderation-controls
    yield* badVendor(
      "xai/invalid-policy-" + tag,
      "chat.xai.policy",
      vendorQuestion(grok, { guidelines: [spec] }),
      "Invalid policy value.",
      "guidelines",
      {},
      { status: 422 },
    );
  yield* xaiDeferredPolicy();
}

function* xaiDeferredPolicy(): Plan {
  // Sources checked 2026-12-18 · chat.xai.policy
  // https://docs.grok.com/developers/advanced-api-usage/custom-moderation-controls
  yield* badVendor(
    "xai/deferred-policy",
    "chat.xai.policy",
    vendorQuestion(grok, {
      deferred: true,
      guidelines: [
        { type: "policy", category: "violence", behavior: "decline" },
      ],
    }),
    "Guidelines are unavailable with deferred requests.",
    "guidelines",
    { modes: ["json"] },
  );
  // Sources checked 2026-12-18 · chat.xai.policy
  // https://docs.grok.com/developers/advanced-api-usage/custom-moderation-controls
  yield* badVendor(
    "xai/multi-agent-policy",
    "chat.xai.policy",
    vendorQuestion("grok-4.20-multi-agent", {
      guidelines: [
        { type: "policy", category: "violence", behavior: "decline" },
      ],
    }),
    "Guidelines are not available on this model.",
    "guidelines",
  );
  for (const field of ["presence_penalty", "frequency_penalty"])
    // Sources checked 2026-12-18 · chat.xai
    // https://docs.grok.com/developers/rest-api-reference/inference/chat-completions
    yield* badVendor(
      "xai/no-" + field,
      grokCap,
      vendorQuestion(grok, { [field]: 0 }),
      "This field is not supported.",
      field,
    );
  const citations = [
    "https://rail.invalid/result",
    "https://example.invalid/bus",
  ];
  const legacy = vendorQuestion("grok-3", {
    search_parameters: {
      from_date: "2025-01-01",
      to_date: "2025-02-01",
      max_search_results: 2,
      mode: "on",
      return_citations: true,
      sources: [
        { type: "web", country: "TW", allowed_websites: ["rail.invalid"] },
        { type: "x" },
      ],
    },
  });
  const value = chat(legacy, ["Service", " starts."], {
    usage: xaiUsage(0, 2),
    common: { service_tier: "default" },
    complete: { citations, output_files: [] },
  });
  value.events[value.events.length - 2] = { ...value.events.at(-2), citations };
  // Sources checked 2026-12-18 · chat.xai
  // https://docs.grok.com/developers/rest-api-reference/inference/chat-completions
  yield* vendor("xai/live-search", grokCap, value, {
    note: "Historical Chat live search profile.",
  });
  const body = vendorQuestion(grok, { deferred: true });
  const request_id = "e4fd753c-5881-4aba-9058-a5708c6e214e";
  const poll = request(
    "/v1/chat/deferred-completion/" + request_id,
    undefined,
    { method: "GET" },
  );
  const final = chat(body, ["The first", " train."], {
    common: { service_tier: "default" },
    usage: xaiUsage(51),
  }).result;
  // Sources checked 2026-12-18 · chat.xai.deferred
  // https://docs.grok.com/developers/rest-api-reference/inference/chat-completions
  yield dialogue(
    "chat/xai/deferred",
    "chat.xai.deferred",
    "json",
    route("chat_completion", grok),
    [
      same(request("/v1/chat/completions", body), json({ request_id })),
      same(poll, { status: 202 }),
      same(poll, json(final)),
    ],
  );
}

function* azure(): Plan {
  const model = "gpt-35-turbo";
  const deployment = "/openai/deployments/rail";
  const path = deployment + "/chat/completions?api-version=2024-05-01-preview";
  const profile: Vendor = {
    api: { family: "chat", path, auth: "api-key" },
    target: { base: deployment },
  };
  const clean = { filtered: false, severity: "safe" };
  const content_filter_results = {
    hate: clean,
    self_harm: clean,
    sexual: clean,
    violence: clean,
  };
  const prompt = [{ prompt_index: 0, content_filter_results }];
  const blank = { id: "", object: "", created: 0, model: "" };
  const blocked = {
    protected_material_text: { detected: true, filtered: true },
  };
  const annotate = (
    start_offset: number,
    end_offset: number,
    check_offset: number,
    denied = false,
  ) => ({
    ...blank,
    choices: [
      {
        index: 0,
        finish_reason: denied ? "content_filter" : null,
        content_filter_offsets: { start_offset, end_offset, check_offset },
        content_filter_results: denied ? blocked : content_filter_results,
      },
    ],
    usage: null,
  });
  for (const denied of [false, true]) {
    const input = vendorQuestion(model, { temperature: 0 }, "Train?");
    const base = chat(input, ["North", " terminal."], {
      include: false,
      finish: denied ? "content_filter" : "stop",
    });
    const message = {
      role: "assistant",
      content: denied ? null : "North terminal.",
    };
    base.result.choices = [
      {
        index: 0,
        message,
        finish_reason: denied ? "content_filter" : "stop",
        content_filter_results: denied ? blocked : content_filter_results,
      },
    ];
    base.result.prompt_filter_results = prompt;
    const part = (d: Obj, finish: string | null = null) =>
      chatChunk(model, [choice(d, finish)], { usage: null });
    base.events = [
      {
        ...blank,
        [denied ? "prompt_filter_results" : "prompt_annotations"]: prompt,
        choices: [],
        usage: null,
      },
      part({ role: "assistant" }),
      part({ content: "North" }),
      annotate(6, 11, 8),
      part({ content: " terminal." }),
      ...(denied ? [] : [part({}, "stop")]),
      annotate(8, 21, 21, denied),
    ];
    // Sources checked 2026-12-18 · chat.azure
    // https://learn.microsoft.com/en-us/azure/foundry/openai/concepts/content-streaming
    yield* vendor("azure/filter-" + denied, "chat.azure", base, profile);
  }
  yield* azureYourData(model, profile);
}

function* azureYourData(model: string, profile: Vendor): Plan {
  const body = vendorQuestion(model, {
    data_sources: [
      {
        type: "azure_search",
        parameters: {
          endpoint: "https://rail.invalid",
          index_name: "schedule",
          authentication: { type: "system_assigned_managed_identity" },
          include_contexts: ["citations", "intent", "all_retrieved_documents"],
        },
      },
    ],
  });
  const context = {
    citations: [
      {
        content: "Platform 1",
        title: "Service",
        url: "https://rail.invalid/doc",
        filepath: "stations.pdf",
        chunk_id: "12",
      },
    ],
    intent: "Platform",
    all_retrieved_documents: [
      {
        search_queries: ["train"],
        data_source_index: 0,
        original_search_score: 1.125,
        rerank_score: 0.91,
      },
      {
        search_queries: ["train"],
        data_source_index: 0,
        original_search_score: 0.48,
        rerank_score: 0.13,
        filter_reason: "rerank",
      },
    ],
  };
  // Sources checked 2026-12-18 · chat.azure.data
  // https://learn.microsoft.com/en-us/azure/ai-foundry/openai/references/on-your-data
  yield* vendor(
    "azure/on-your-data",
    "chat.azure.data",
    chat(body, [], {
      include: false,
      message: { role: "assistant", content: "Rail [doc1]", context },
      deltas: [
        { role: "assistant", context },
        { content: "Rail" },
        { content: " [doc1]" },
      ],
      initial: null,
      gate: live("Rail", "doc1"),
    }),
    {
      ...profile,
      note: "Historical On Your Data deployment and retrieval metadata.",
    },
  );
}

export function* adapters(): Plan {
  yield* mistral();
  yield* groq();
  yield* ollama();
  yield* xai();
  yield* azure();
}
