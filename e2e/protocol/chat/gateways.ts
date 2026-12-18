import { comment, json, live, signal, type Obj } from "../contract";
import {
  type Generation,
  type Plan,
  generationReply,
  generationRequest,
  providerRequest,
  route,
  same,
  variants,
} from "../examples";
import { chat, chatChunk } from "../fixtures/chat";
import { clip, imageURI, pcm, pdfURI, uri, wave } from "../fixtures/media";
import {
  badVendor,
  functionTurn,
  thoughts,
  tool,
  toolHistory,
  vendor,
  vendorQuestion,
  type Vendor,
} from "./vendors";
import {
  claude,
  details,
  signed,
  legacy,
  openai,
  gatewayUsage,
} from "./gateway-common";
import { vercelGateway, vercelHosted } from "./vercel";

export const routerProfile: Vendor = {
  api: { family: "chat", base: "/api" },
  target: { dialect: "openrouter", base: "/api" },
  error: (message, _field, status) =>
    json(
      {
        error: {
          code: status,
          message,
          metadata: { error_type: "invalid_request" },
        },
      },
      status,
    ),
};

const routing = "chat.router.routing";

const reason = "chat.router.reason";

const tools = "chat.router.tools";

export function routerWire(
  source: Generation,
  provider = "OpenAI",
  extra: Obj = {},
  native = "stop",
  id = "gen-1798000120-h27wire",
): Generation {
  const common = {
    provider,
    id,
    created: source.result.created,
    system_fingerprint: null,
  };
  const choice0 = (source.result.choices as Obj[])[0];
  const finish = choice0.finish_reason;
  const result: Obj = {
    ...source.result,
    ...common,
    choices: [{ ...choice0, native_finish_reason: native }],
    ...extra,
  };
  const events: Obj[] = [];
  for (const event of source.events) {
    const choices = event.choices as Obj[];
    if (!choices.length) continue;
    const { usage: _usage, ...rest } = event;
    if (choices[0].finish_reason != null) continue;
    events.push({
      ...rest,
      ...common,
      choices: choices.map((c) => ({ ...c, native_finish_reason: null })),
    });
  }
  const last = {
    index: 0,
    delta: { role: "assistant", content: "" },
    finish_reason: finish,
    native_finish_reason: native,
  };
  events.push(chatChunk(String(result.model), [last], common));
  events.push(
    chatChunk(String(result.model), [last], {
      ...common,
      usage: source.result.usage,
      ...extra,
    }),
  );
  return {
    ...source,
    result,
    events,
    streamOptions: undefined,
    replyHeaders: { "x-generation-id": id },
  };
}

function* reasonControls(): Plan {
  for (const anthropic of [false, true]) {
    const model = anthropic ? claude : "openai/gpt-5.6-sol";
    const previous = anthropic ? [details[0]] : details.slice(1);
    const body = {
      model,
      tools: [tool],
      messages: toolHistory({
        reasoning: "Find the stop.",
        reasoning_details: previous,
      }),
      reasoning: anthropic
        ? { enabled: true }
        : {
            effort: "high",
            context: "current_turn",
            summary: "detailed",
            mode: "standard",
          },
    };
    // Sources checked 2026-12-18 · chat.router.reason
    // https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
    yield* vendor(
      "router/detail-" + (anthropic ? "signature" : "encrypted"),
      reason,
      routerWire(
        signed(body, anthropic),
        anthropic ? "Anthropic" : "OpenAI",
        {},
        anthropic ? "end_turn" : "stop",
      ),
      routerProfile,
    );
  }
  for (const [tag, options, model, visible] of [
    [
      "budget",
      { reasoning: { max_tokens: 1536, enabled: true } },
      legacy,
      true,
    ],
    ["hidden", { reasoning: { exclude: true, effort: "low" } }, openai, false],
    ["off", { reasoning: { enabled: false } }, legacy, false],
    [
      "auto",
      { reasoning: { summary: "auto", context: "auto" } },
      "openai/gpt-5.6-sol",
      true,
    ],
    [
      "long",
      { reasoning: { summary: "auto", context: "all_turns" } },
      "openai/gpt-5.6-sol",
      true,
    ],
    [
      "short",
      { reasoning: { summary: "concise", effort: "high" } },
      openai,
      true,
    ],
    ["flat", { reasoning_effort: "high" }, openai, true],
    [
      "pro",
      { reasoning: { mode: "pro", effort: "high" } },
      "openai/gpt-6.2-astra",
      true,
    ],
  ] as const) {
    const input = vendorQuestion(model, { ...options, max_tokens: 4096 });
    // Sources checked 2026-12-18 · chat.router.reason
    // https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
    yield* vendor(
      "router/reason-" + tag,
      reason,
      routerWire(
        visible
          ? thoughts(input, "reasoning")
          : chat(input, ["Info", " only."], {
              usage: tag === "hidden" ? gatewayUsage : undefined,
            }),
        model.startsWith("anthropic") ? "Anthropic" : "OpenAI",
      ),
      routerProfile,
    );
  }
  yield* reasonControlsRouterConfiguration();
}

function* reasonControlsRouterConfiguration(): Plan {
  const update = {
    model: "openai/gpt-6.2-sol",
    messages: [
      { role: "user", content: "Earlier." },
      { role: "assistant", content: "10:00" },
      {
        role: "developer",
        content: "Continue.",
        configuration_update: { reasoning: { effort: "high" } },
      },
      { role: "user", content: "Later?" },
    ],
    reasoning: { effort: "low" },
  };
  // Sources checked 2026-12-18 · chat.router.reason
  // https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
  yield* vendor(
    "router/configuration",
    reason,
    routerWire(thoughts(update, "reasoning")),
    routerProfile,
  );
  for (const flat of [true, false]) {
    // Sources checked 2026-12-18 · chat.router.reason
    // https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
    yield* badVendor(
      "router/conflict-" + flat,
      reason,
      vendorQuestion(legacy, {
        reasoning: { max_tokens: 2048, ...(flat ? {} : { effort: "high" }) },
        ...(flat ? { reasoning_effort: "high" } : {}),
      }),
      "Use only one budget or effort setting.",
      "reasoning",
      routerProfile,
    );
  }
}

function* routeControls(): Plan {
  const { body, billing, openrouter_metadata } = routeControlsBodySetup();
  // Sources checked 2026-12-18 · chat.router.routing
  // https://openrouter.ai/openapi.json
  yield* vendor(
    "router/fallback",
    routing,
    routerWire(
      chat(body, ["From", " OpenAI."], {
        model: openai,
        usage: billing,
        headers: {
          "http-referer": "https://example.invalid/",
          "x-openrouter-title": "Protocol samples",
          "x-openrouter-metadata": "enabled",
        },
      }),
      "OpenAI",
      { openrouter_metadata },
    ),
    routerProfile,
  );
  for (const by of ["price", "throughput", "latency", "exacto"]) {
    const request = vendorQuestion("meta-llama/llama-3.3-70b-instruct", {
      provider: {
        sort: { by, partition: "model" },
        preferred_max_latency: 10,
        preferred_min_throughput: 12,
        ignore: ["Google"],
        quantizations: ["fp8"],
        enforce_distillable_text: false,
        tee: false,
      },
      min_p: 0.05,
      top_a: 0.11,
      top_k: 9,
      repetition_penalty: 1.07,
      top_p: 0.95,
      temperature: 0.5,
      seed: 0,
      logprobs: true,
      top_logprobs: 1,
    });
    const value = chat(request, ["One", " more."], { usage: billing });
    const scores = ["One", " more."].map((token) => ({
      token,
      logprob: -0.2,
      bytes: [...Buffer.from(token)],
      top_logprobs: [],
    }));
    const first = (value.result.choices as Obj[])[0];
    first.logprobs = { content: scores, refusal: null };
    for (const i of [1, 2])
      (value.events[i].choices as Obj[])[0].logprobs = {
        content: [scores[i - 1]],
        refusal: null,
      };
    // Sources checked 2026-12-18 · chat.router.routing
    // https://openrouter.ai/openapi.json
    yield* vendor(
      "router/sort-" + by,
      routing,
      routerWire(value, "Fireworks"),
      routerProfile,
    );
  }
  for (const mode of ["automatic", "manual", "openai"]) {
    const cache = { type: "ephemeral", ttl: "1h" };
    const isOpenAI = mode === "openai";
    const content = {
      type: "text",
      text: "Gate 5. ".repeat(1200),
      ...(mode === "manual" ? { cache_control: cache } : {}),
      ...(isOpenAI ? { prompt_cache_breakpoint: { mode: "explicit" } } : {}),
    };
    const input = vendorQuestion(
      isOpenAI ? "openai/gpt-6.2-sol" : claude,
      {
        ...(mode === "automatic" ? { cache_control: cache } : {}),
        ...(isOpenAI
          ? {
              prompt_cache_key: "router-104",
              prompt_cache_options: { mode: "explicit", ttl: "30m" },
            }
          : {}),
      },
      [content, { type: "text", text: "Which gate?" }],
    );
    // Sources checked 2026-12-18 · chat.router.routing
    // https://openrouter.ai/openapi.json
    yield* vendor(
      "router/cache-" + mode,
      routing,
      routerWire(
        chat(input, ["Gate", " five."], {
          usage: {
            ...billing,
            prompt_tokens: 6020,
            total_tokens: 6058,
            prompt_tokens_details: {
              cached_tokens: 4608,
              cache_write_tokens: 1024,
            },
          },
        }),
        isOpenAI ? "OpenAI" : "Anthropic",
      ),
      routerProfile,
    );
  }
  yield* routeControlsProviderError();
}

function routeControlsBodySetup() {
  const body = vendorQuestion("openrouter/auto", {
    models: [claude, openai],
    route: "fallback",
    service_tier: "default",
    provider: {
      order: ["Anthropic", "OpenAI"],
      only: ["Anthropic", "OpenAI"],
      allow_fallbacks: true,
      require_parameters: true,
      data_collection: "deny",
      zdr: true,
      max_price: { prompt: "10", completion: "25" },
    },
    trace: {
      trace_id: "9bf3ae53ca7d29da9bf3ae53ca7d29da",
      trace_name: "bus",
      span_name: "west",
      generation_name: "example",
      parent_span_id: "ab27d83b76bc0011",
    },
    metadata: { visit: "3" },
    session_id: "session_4X1",
    user: "user_R2",
  });
  const billing = {
    ...gatewayUsage,
    is_byok: true,
    cost: 0.000312,
    cost_details: {
      upstream_inference_cost: 0.0003,
      upstream_inference_prompt_cost: 0.0001,
      upstream_inference_completions_cost: 0.0002,
      upstream_inference_request_cost: 0,
      server_tool_cost: 0,
    },
  };
  const openrouter_metadata = {
    attempt: 2,
    is_byok: true,
    requested: body.model,
    region: "us",
    strategy: "fallback",
    summary: "Second provider.",
    generation_time: 172,
    endpoints: {
      total: 2,
      available: [
        { model: claude, provider: "Anthropic", selected: false },
        { model: openai, provider: "OpenAI", selected: true },
      ],
    },
  };
  return { body, billing, openrouter_metadata };
}

function* routeControlsProviderError(): Plan {
  const original = vendorQuestion(openai);
  const error = {
    code: 502,
    message: "No endpoint available.",
    metadata: {
      error_type: "provider_unavailable",
      provider_name: "OpenAI",
      provider_code: "overloaded",
      raw: '{"error":{"code":"overloaded"}}',
    },
  };
  // Sources checked 2026-12-18 · chat.router.routing
  // https://openrouter.ai/openapi.json
  yield* variants(
    "chat/router/provider-error",
    routing,
    ["json", "sse"] as const,
    route("chat_completion", openai, routerProfile.target),
    (mode) => {
      const api = routerProfile.api!;
      const client = generationRequest(mode, api, { body: original });
      return same(
        client,
        json({ error }, 502),
        mode === "sse" ? { control: "rejected" } : undefined,
        providerRequest(client, api),
      );
    },
  );
}

function* serverTools(): Plan {
  const { cite, value } = serverToolsCiteSetup();
  // Sources checked 2026-12-18 · chat.router.tools chat.router.reason
  // https://openrouter.ai/openapi.json
  // https://openrouter.ai/docs/guides/best-practices/reasoning-tokens
  yield* vendor(
    "router/hosted",
    tools + " " + reason,
    routerWire(value),
    routerProfile,
  );
  yield* serverToolsRouterDeferred();
  const file = {
    type: "file",
    file: { filename: "trip.pdf", file_data: pdfURI },
  };
  const marked = {
    type: "file",
    file: {
      name: "trip.pdf",
      hash: "sha256-placeholder",
      content: [
        { type: "text", text: "Trip" },
        { type: "image_url", image_url: { url: imageURI } },
      ],
    },
  };
  // Sources checked 2026-12-18 · chat.router.tools
  // https://openrouter.ai/openapi.json
  yield* vendor(
    "router/parser",
    tools,
    routerWire(
      chat(
        vendorQuestion(
          openai,
          {
            plugins: [
              { id: "file-parser", pdf: { engine: "mistral-ocr" } },
              { id: "web", engine: "exa", max_results: 2 },
            ],
          },
          [file, { type: "text", text: "Check this PDF." }],
        ),
        [],
        {
          message: {
            role: "assistant",
            content: "Trip valid.",
            annotations: [marked, cite],
          },
          deltas: [
            { annotations: [marked] },
            { content: "Trip" },
            { content: " valid." },
            { annotations: [cite] },
          ],
          gate: live("Trip", "valid"),
        },
      ),
    ),
    routerProfile,
  );
  yield* serverToolsRouterSafeguard();
}

function serverToolsCiteSetup() {
  const hosted = {
    type: "openrouter:web_search",
    parameters: {
      max_results: 3,
      max_uses: 2,
      allowed_domains: ["rail.invalid"],
    },
  };
  const server = {
    type: "reasoning.server_tool_call",
    id: "rs_search",
    index: 0,
    tool_call_id: "srv_previous",
    tool_name: "openrouter:web_search",
    arguments: '{"query":"schedule"}',
    result: '{"departures":["09:35"]}',
  };
  const before = {
    role: "assistant",
    content: "09:35",
    reasoning_details: [server],
  };
  const serverBody = {
    model: openai,
    tools: [hosted],
    messages: [
      { role: "user", content: "When?" },
      before,
      { role: "user", content: "Where?" },
    ],
    stop_server_tools_when: [
      { type: "step_count_is", step_count: 4 },
      { type: "has_tool_call", tool_name: "departure" },
      { type: "max_tokens_used", max_tokens: 1600 },
      { type: "max_cost", max_cost_in_dollars: 0.25 },
      { type: "finish_reason_is", reason: "stop" },
    ],
  };
  const url = "https://rail.invalid/trip";
  const cite = {
    type: "url_citation",
    url_citation: {
      title: "Stations",
      start_index: 0,
      end_index: 4,
      url,
      content: "Pier",
    },
  };
  const current = {
    ...server,
    id: "rs_2",
    tool_call_id: "srv_current",
    arguments: '{"query":"location"}',
    result: '{"where":"Pier"}',
  };
  const usage = {
    ...gatewayUsage,
    server_tool_use_details: {
      tool_calls_requested: 1,
      tool_calls_executed: 1,
      web_search_requests: 1,
    },
  };
  const value = chat(serverBody, [], {
    message: {
      role: "assistant",
      content: "Pier 1",
      reasoning_details: [current],
      annotations: [cite],
    },
    deltas: [
      { reasoning_details: [current] },
      { content: "Pier" },
      { content: " 1" },
      { annotations: [cite] },
    ],
    gate: live("Pier", " 1"),
    usage,
  });
  return { cite, value };
}

function* serverToolsRouterDeferred(): Plan {
  for (const type of ["regex", "bm25", "custom"]) {
    const body = vendorQuestion(claude, {
      tools: [
        { ...tool, defer_loading: true },
        ...(type === "custom"
          ? [
              {
                type: "function",
                function: {
                  name: "search",
                  description: "Find tool names.",
                  parameters: {
                    type: "object",
                    properties: { query: { type: "string" } },
                    required: ["query"],
                  },
                },
              },
            ]
          : []),
      ],
      deferred_tools: {
        protocol: "v1",
        profile: "universal",
        scope: "all",
        validation: "runtime",
        interface: "wrappers",
        search: {
          type,
          max_results: 3,
          ...(type === "custom"
            ? { tool_id: "search", result_key: "matches" }
            : {}),
        },
        announce_catalog_changes: true,
        min_deferred_tools: 1,
      },
    });
    // Sources checked 2026-12-18 · chat.router.tools
    // https://openrouter.ai/openapi.json
    yield* vendor(
      "router/deferred-" + type,
      tools,
      routerWire(
        functionTurn(body, {
          usage: {
            ...gatewayUsage,
            deferred_tools_details: {
              turns: 2,
              prompt_tokens: 133,
              completion_tokens: 50,
              total_tokens: 183,
            },
          },
        }),
        "Anthropic",
        {},
        "tool_use",
      ),
      routerProfile,
    );
  }
}

function* serverToolsRouterSafeguard(): Plan {
  const armor = {
    type: "dangerous_tool_use",
    status: {
      type: "available",
      tool_uses: {
        call_T2: { type: "evaluated", outcome: "not_flagged" },
      },
    },
  };
  // Sources checked 2026-12-18 · chat.router.tools
  // https://openrouter.ai/openapi.json
  yield* vendor(
    "router/safeguard",
    tools,
    routerWire(
      functionTurn(
        vendorQuestion(claude, {
          tools: [tool],
          plugins: [
            {
              id: "armor",
              mode: "audit",
              output_mode: "claude_code_compatibility",
            },
          ],
        }),
      ),
      "Anthropic",
      { safeguard_results: [armor] },
      "tool_use",
    ),
    routerProfile,
  );
  // Sources checked 2026-12-18 · chat.router.tools
  // https://openrouter.ai/openapi.json
  yield* vendor(
    "router/modalities",
    tools,
    routerWire(
      chat(
        vendorQuestion("google/gemini-4-hydrogen", {}, [
          { type: "text", text: "Identify the station." },
          { type: "image_url", image_url: { url: imageURI } },
          { type: "input_audio", input_audio: { format: "wav", data: wave() } },
          { type: "video_url", video_url: { url: uri("video/mp4", clip) } },
        ]),
      ),
      "Google",
    ),
    routerProfile,
  );
}

function* streaming(): Plan {
  for (const kind of [
    "ok",
    "include",
    "omit",
    "debug",
    "error",
    "only-error",
  ]) {
    const debug = kind === "debug";
    const failed = kind.includes("error");
    const body = vendorQuestion(
      openai,
      debug ? { debug: { echo_upstream_body: true } } : {},
      "Ask about Platform 8.",
    );
    const wire = routerWire(chat(body, ["Platform", " 8."]));
    if (kind === "include" || kind === "omit")
      wire.streamOptions = { include_usage: kind === "include" };
    if (debug)
      wire.events.unshift({
        ...wire.events[0],
        choices: [],
        debug: {
          echo_upstream_body: {
            model: "gpt-5.4",
            messages: body.messages,
            stream: true,
          },
        },
      });
    if (failed) {
      const first = wire.events[0];
      const error = {
        ...first,
        error: {
          code: 502,
          message: "Provider disconnected.",
          metadata: { error_type: "provider_unavailable" },
        },
        choices: [{ index: 0, delta: { content: "" }, finish_reason: "error" }],
      };
      wire.events =
        kind === "only-error" ? [error] : [...wire.events.slice(0, -2), error];
      if (kind === "only-error") wire.gate = { control: "rejected" };
      wire.omitDone = true;
    }
    // Sources checked 2026-12-18 · chat.router.events chat.router.debug
    // https://openrouter.ai/docs/api/reference/streaming
    // https://openrouter.ai/docs/api_reference/debugging
    yield* variants(
      "chat/router/stream-" + kind,
      debug ? "chat.router.events chat.router.debug" : "chat.router.events",
      ["sse"] as const,
      route("chat_completion", openai, routerProfile.target),
      (mode) => {
        const api = routerProfile.api!;
        const client = generationRequest(mode, api, wire);
        const offered = generationReply(mode, api, wire);
        offered.feed!.frames.unshift(comment(" OPENROUTER PROCESSING"));
        return same(client, offered, wire.gate, providerRequest(client, api));
      },
    );
  }
}

export function* gateways(): Plan {
  yield* vercelGateway();
  yield* reasonControls();
  yield* routeControls();
  yield* serverTools();
  yield* streaming();
  yield* catalog();
  yield* vercelHosted();
}

function* catalog(): Plan {
  const catalogCap = "chat.router.catalog";
  const capability = "chat.router.update";
  const model = "openai/gpt-6-sol";
  const q = { role: "user", content: "Check once." };
  const old = { role: "assistant", content: "Earlier." };
  const update = {
    role: "system",
    content: "",
    configuration_update: { reasoning: { effort: "high" } },
  };
  const dev = { ...update, role: "developer" };
  for (const [tag, messages] of Object.entries({
    ahead: [update, q],
    after: [q, update],
    developer: [q, old, dev, q],
    replay: [update, q, old, q],
  })) {
    // Sources checked 2026-12-18 · chat.router.update
    // https://openrouter.ai/docs/cookbook/evaluate-and-optimize/model-migrations/gpt-6
    yield* vendor(
      "router/update-" + tag,
      capability,
      routerWire(
        thoughts(
          { model, messages, reasoning: { effort: "low" } },
          "reasoning",
        ),
      ),
      routerProfile,
    );
  }
  for (const [tag, body] of Object.entries({
    adjacent: { model, messages: [q, old, update, dev, q] },
    wrongRole: { model, messages: [q, old, { ...update, role: "user" }] },
    pro: { model, reasoning: { mode: "pro" }, messages: [q, old, update, q] },
    none: {
      model: "openai/gpt-6-astra",
      messages: [
        q,
        old,
        { ...update, configuration_update: { reasoning: { effort: "none" } } },
        q,
      ],
    },
  }))
    // Sources checked 2026-12-18 · chat.router.update
    // https://openrouter.ai/docs/cookbook/evaluate-and-optimize/model-migrations/gpt-6
    yield* badVendor(
      "router/update-invalid-" + tag,
      capability,
      body,
      "Invalid effort update.",
      "messages",
      routerProfile,
    );
  yield* catalogRouterServer(catalogCap);
  const policy: Vendor = {
    ...routerProfile,
    error: (message) =>
      json(
        {
          error: {
            code: 403,
            message,
            metadata: { error_type: "refusal", provider_code: "bio_policy" },
          },
        },
        403,
      ),
  };
  // Sources checked 2026-12-18 · chat.router.catalog
  // https://openrouter.ai/openapi.json
  yield* badVendor(
    "router/provider-policy",
    catalogCap,
    vendorQuestion(model),
    "Policy block.",
    "messages",
    policy,
  );
  // Sources checked 2026-12-18 · chat.router.catalog
  // https://openrouter.ai/openapi.json
  yield* vendor(
    "router/ordinary-refusal",
    catalogCap,
    routerWire(
      chat(vendorQuestion(model), [], {
        message: {
          role: "assistant",
          content: null,
          refusal: "Cannot answer.",
        },
        finish: "content_filter",
        deltas: [{ refusal: "Cannot" }, { refusal: " answer." }],
        gate: live(signal("Cannot", "refusal"), signal("answer", "refusal")),
      }),
      "OpenAI",
      {},
      "content_filter",
    ),
    routerProfile,
  );
  yield* catalogRouterAudio();
}

function* catalogRouterServer(catalogCap: string): Plan {
  const registered = [
    "advisor",
    "bash",
    "datetime",
    "files",
    "fusion",
    "image_generation",
    "experimental__search_models",
    "subagent",
    "web_fetch",
    "web_search",
  ];
  for (const name of registered) {
    const server = {
      type: "openrouter:" + name,
      ...(name === "datetime"
        ? { parameters: { timezone: "Asia/Taipei" } }
        : {}),
    };
    const input = vendorQuestion(
      openai,
      { tools: [server], tool_choice: "auto" },
      "Reply with a greeting.",
    );
    // Sources checked 2026-12-18 · chat.router.catalog
    // https://openrouter.ai/openapi.json
    yield* vendor(
      "router/server-" + name,
      catalogCap,
      routerWire(chat(input)),
      routerProfile,
    );
  }
  for (const plugin of [
    { id: "context-compression", engine: "middle-out" },
    { id: "web-fetch", max_uses: 1, allowed_domains: ["rail.invalid"] },
    { id: "moderation" },
    { id: "response-healing" },
    { id: "auto-router", allowed_models: [openai, claude], pin_model: true },
    { id: "auto-beta-router", cost_tier: "high" },
    { id: "pareto-router", max_price: 8, price_source: "weighted_avg" },
    { id: "switchyard-router", algorithm: "capability" },
    { id: "jev-router", models: [openai, claude] },
    {
      id: "alignment",
      mode: "audit",
      rules: [{ rule: "Answer in one sentence.", watch: ["content"] }],
    },
    { id: "fusion", preset: "general-fast" },
  ]) {
    const input = vendorQuestion(
      plugin.id.endsWith("-router") ? "openrouter/auto" : openai,
      {
        plugins: [plugin],
        ...(plugin.id === "response-healing"
          ? { response_format: { type: "json_object" } }
          : {}),
      },
      "Return one JSON object.",
    );
    // Sources checked 2026-12-18 · chat.router.catalog
    // https://openrouter.ai/openapi.json
    yield* vendor(
      "router/plugin-" + plugin.id,
      catalogCap,
      routerWire(chat(input, ['{"trip":', '"N"}'], { model: openai })),
      {
        ...routerProfile,
        note: "Schema probe for the plugin declaration. The provider response is synthetic.",
      },
    );
  }
  for (const type of ["grammar", "python"]) {
    const response_format =
      type === "grammar"
        ? { type, grammar: 'root ::= "east" | "west"' }
        : { type };
    // Sources checked 2026-12-18 · chat.router.catalog
    // https://openrouter.ai/openapi.json
    yield* vendor(
      "router/format-" + type,
      catalogCap,
      routerWire(
        chat(
          vendorQuestion("meta-llama/llama-3.3-70b-instruct", {
            response_format,
          }),
          type === "grammar" ? ["ea", "st"] : ["value", " = 2"],
          { include: false },
        ),
        "Fireworks",
      ),
      {
        ...routerProfile,
        note: "ChatRequest format schema. Endpoint support depends on provider selection.",
      },
    );
  }
}

function* catalogRouterAudio(): Plan {
  const audioBody = vendorQuestion("openai/gpt-audio", {
    modalities: ["text", "audio"],
    audio: { voice: "alloy", format: "pcm16" },
  });
  const a = pcm(24000, 480, 258);
  const b = pcm(24000, 480, 587);
  // Sources checked 2026-12-18 · chat.router.audio
  // https://openrouter.ai/docs/guides/overview/multimodal/audio
  yield* vendor(
    "router/audio",
    "chat.router.audio",
    routerWire(
      chat(audioBody, [], {
        gate: live(signal(a, "audio"), signal(b, "audio")),
        deltas: [
          { audio: { id: "audio_demo" } },
          { audio: { transcript: "One", data: a } },
          { audio: { data: b, transcript: " tone." } },
          { audio: { expires_at: 1_798_003_722 } },
        ],
        usage: {
          prompt_tokens: 17,
          completion_tokens: 36,
          total_tokens: 53,
          completion_tokens_details: { audio_tokens: 29 },
        },
      }),
    ),
    { ...routerProfile, modes: ["sse"] },
  );
}
