import { live } from "../contract";
import { type Plan } from "../examples";
import { chat } from "../fixtures/chat";
import { pdfURI } from "../fixtures/media";
import {
  badVendor,
  functionTurn,
  tool,
  toolHistory,
  vendor,
  vendorQuestion,
  type Vendor,
} from "./vendors";
import {
  claude,
  legacy,
  openai,
  signed,
  gatewayUsage,
  details,
} from "./gateway-common";

const vercel: Vendor = { target: { dialect: "vercel" } };

export function* vercelGateway(): Plan {
  const r = "chat.vercel.reason";
  const routing = "chat.vercel.routing";
  const tools = "chat.vercel.tools";
  for (const [tag, reasoning, model, output] of [
    ["enabled", { enabled: true }, claude, "detail"],
    ["budget", { max_tokens: 2048 }, legacy, "detail"],
    ["effort", { effort: "high" }, openai, "summary"],
    ["none", { effort: "none" }, openai, "none"],
    ["off", { enabled: false }, legacy, "none"],
    ["exclude", { effort: "medium", exclude: true }, openai, "excluded"],
    ["adaptive", { effort: "high" }, "anthropic/claude-opus-4.7", "excluded"],
  ] as const) {
    const input = vendorQuestion(model, { reasoning, max_tokens: 4096 });
    const wire =
      output === "detail" || output === "summary"
        ? signed(input, output === "detail")
        : chat(input, ["Platform", " 4."], {
            usage: output === "excluded" ? gatewayUsage : undefined,
          });
    // Sources checked 2026-12-18 · chat.vercel.reason
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/reasoning
    yield* vendor("vercel/reason-" + tag, r, wire, vercel);
  }
  // Sources checked 2026-12-18 · chat.vercel.reason
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/reasoning
  yield* badVendor(
    "vercel/reason-conflict",
    r,
    vendorQuestion(claude, { reasoning: { max_tokens: 2048, effort: "high" } }),
    "Specify budget or effort.",
    "reasoning",
    vercel,
  );
  // Sources checked 2026-12-18 · chat.vercel.reason
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/reasoning
  yield* badVendor(
    "vercel/new-fixed",
    r,
    vendorQuestion("anthropic/claude-opus-4.7", {
      reasoning: { max_tokens: 2048 },
    }),
    "This model uses adaptive thinking.",
    "reasoning.max_tokens",
    vercel,
  );
  for (const sort of ["cost", "ttft", "tps"]) {
    const body = vendorQuestion(claude, { provider: { sort } });
    // Sources checked 2026-12-18 · chat.vercel.routing
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/advanced
    yield* vendor("vercel/sort-" + sort, routing, chat(body), vercel);
  }
  yield* vercelGatewayVercelFallback(routing);
  const manual = {
    model: claude,
    messages: [
      {
        role: "system",
        content: [
          {
            type: "text",
            text: "Schedule. ".repeat(2100),
            cache_control: { type: "ephemeral" },
          },
        ],
      },
      {
        role: "user",
        content: [
          { type: "file", file: { filename: "ferry.pdf", file_data: pdfURI } },
          { type: "text", text: "Read one row." },
        ],
      },
    ],
  };
  // Sources checked 2026-12-18 · chat.vercel.routing chat.vercel.tools
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/advanced
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/tool-calling
  yield* vendor(
    "vercel/cache-file",
    routing + " " + tools,
    chat(manual, ["North", " dock."], {
      usage: {
        ...gatewayUsage,
        prompt_tokens: 2740,
        total_tokens: 2778,
        prompt_tokens_details: { cached_tokens: 2500 },
      },
    }),
    vercel,
  );
  // Sources checked 2026-12-18 · chat.vercel.reason chat.vercel.tools
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/reasoning
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/tool-calling
  yield* vendor(
    "vercel/tool",
    r + " " + tools,
    functionTurn({
      model: claude,
      tools: [tool],
      tool_choice: "auto",
      messages: toolHistory({
        reasoning: "Earlier",
        reasoning_details: [{ ...details[0], text: "Earlier" }],
      }),
    }),
    vercel,
  );
}

function* vercelGatewayVercelFallback(routing: string): Plan {
  const fallbacks = [openai, "google/gemini-3.6-flash"];
  for (const nested of [false, true]) {
    const options = {
      gateway: {
        order: ["vertex", "anthropic"],
        only: ["vertex", "anthropic", "openai"],
        ...(nested ? { models: fallbacks } : {}),
        caching: "auto",
      },
    };
    const input = vendorQuestion(claude, {
      providerOptions: options,
      ...(nested ? {} : { models: fallbacks }),
    });
    const routingInfo = {
      originalModelId: claude,
      resolvedProvider: "openai",
      canonicalSlug: openai,
      finalProvider: "openai",
      modelAttemptCount: 2,
      totalProviderAttemptCount: 2,
      fallbacksAvailable: ["anthropic", "openai"],
      modelAttempts: [
        {
          canonicalSlug: claude,
          success: false,
          providerAttemptCount: 1,
          providerAttempts: [
            {
              provider: "vertex",
              credentialType: "system",
              success: false,
              startTime: 1798000120042,
              endTime: 1798000120131,
            },
          ],
        },
        {
          canonicalSlug: openai,
          success: true,
          providerAttemptCount: 1,
          providerAttempts: [
            {
              provider: "openai",
              credentialType: "system",
              success: true,
              startTime: 1798000120144,
              endTime: 1798000120825,
            },
          ],
        },
      ],
    };
    const meta = {
      gateway: {
        routing: routingInfo,
        cost: "0.00345",
        marketCost: "0.00398",
        generationId: "gen_v_490",
      },
    };
    const value = chat(input, ["Fallback", " response."], {
      model: openai,
      complete: { provider_metadata: meta },
    });
    value.events[value.events.length - 1] = {
      ...value.events.at(-1),
      provider_metadata: meta,
    };
    // Sources checked 2026-12-18 · chat.vercel.routing
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/advanced
    yield* vendor(
      "vercel/fallback-" + (nested ? "nested" : "top"),
      routing,
      value,
      vercel,
    );
  }
}

export function* vercelHosted(): Plan {
  const session = "sess_Test_143";
  for (const style of ["body", "header", "options", "affinity", "disabled"]) {
    const enabled = style !== "disabled";
    const params =
      style === "body"
        ? { session_id: session }
        : style === "options" || !enabled
          ? {
              providerOptions: {
                gateway: {
                  sessionId: session,
                  sessionAffinity: enabled,
                  sort: "ttft",
                },
              },
            }
          : {};
    const headers: Record<string, string> | undefined =
      style === "header"
        ? { "x-session-id": session }
        : style === "affinity"
          ? { "x-session-affinity": session }
          : undefined;
    const provider_metadata = {
      gateway: {
        routing: {
          clientSessionId: session,
          clientSessionIdSource: "explicit",
          finalProvider: "anthropic",
          ...(enabled
            ? { affinity: { pinned: true, pinnedProvider: "anthropic" } }
            : {}),
        },
      },
    };
    const value = chat(vendorQuestion(claude, params), ["Still", " here."], {
      headers,
      complete: { provider_metadata },
    });
    value.events[value.events.length - 1] = {
      ...value.events.at(-1),
      provider_metadata,
    };
    // Sources checked 2026-12-18 · chat.vercel.affinity
    // https://vercel.com/docs/ai-gateway/models-and-providers/session-affinity
    yield* vendor(
      "vercel/session-" + style,
      "chat.vercel.affinity",
      value,
      vercel,
    );
  }

  const dual = chat(
    vendorQuestion("deepseek/deepseek-v3.1", { reasoning: { enabled: true } }),
    [],
    {
      message: { role: "assistant", content: "East.", reasoning: "Check." },
      deltas: [
        { content: "<think>Check." },
        { content: "</think>" },
        { content: "East." },
      ],
      gate: live("Check.", "East."),
    },
  );
  // Sources checked 2026-12-18 · chat.vercel.reason
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/reasoning
  yield* vendor("vercel/tagged", "chat.vercel.reason", dual, {
    ...vercel,
    note: "Automatic extraction profile. Only the nonstreaming object separates tagged text into reasoning.",
  });
  yield* vercelHostedFreeParallel();
}

function* vercelHostedFreeParallel(): Plan {
  for (const name of [
    "browserbase_search",
    "deepseek_search",
    "exa_search",
    "parallel_search",
    "perplexity_search",
    "tako_search",
    "browserbase_fetch",
    "deepseek_fetch",
    "tako_contents",
  ]) {
    const config =
      name === "parallel_search"
        ? { objective: "Train schedule" }
        : name.endsWith("_search")
          ? { query: "Train schedule" }
          : { url: "https://rail.invalid/schedule" };
    const descriptor = { type: "vercel:" + name, config };
    const input = vendorQuestion("openai/gpt-6-astra", {
      tools: [descriptor],
      tool_choice: "required",
      max_tokens: 128,
    });
    const provider_metadata = {
      gateway: { gatewayToolCalls: { [name]: 1 }, cost: "0.00514" },
    };
    const value = chat(input, [], {
      message: { role: "assistant", content: "Platform 4.", provider_metadata },
      deltas: [{ content: "Platform" }, { content: " 4." }],
      finalDelta: { provider_metadata },
      gate: live("Platform", " 4"),
    });
    // Sources checked 2026-12-18 · chat.vercel.search
    // https://vercel.com/docs/ai-gateway/models-and-providers/web-search#using-ai-gateway-search-tools-with-chat-completions
    yield* vendor("vercel/hosted-" + name, "chat.vercel.search", value, {
      ...vercel,
      note: "The guide identifies the count location. The keys inside the map and its streaming placement are synthetic extension probes.",
    });
    if (name === "parallel_search") {
      const free = vendorQuestion("openai/gpt-6-astra", {
        tools: [
          {
            type: descriptor.type,
            config: { objective: "Train schedule", mode: "fast" },
          },
        ],
        tool_choice: "required",
      });
      // Sources checked 2026-12-18 · chat.vercel.search
      // https://vercel.com/docs/ai-gateway/models-and-providers/web-search#using-ai-gateway-search-tools-with-chat-completions
      yield* vendor(
        "vercel/free-parallel",
        "chat.vercel.search",
        chat(free),
        vercel,
      );
    }
    if (name === "exa_search") {
      // Sources checked 2026-12-18 · chat.vercel.search
      // https://vercel.com/docs/ai-gateway/models-and-providers/web-search#using-ai-gateway-search-tools-with-chat-completions
      yield* badVendor(
        "vercel/reserved-name",
        "chat.vercel.search",
        {
          ...input,
          tools: [descriptor, { type: "function", function: { name } }],
        },
        "Reserved server tool name.",
        "tools",
        vercel,
      );
      // Sources checked 2026-12-18 · chat.vercel.search
      // https://vercel.com/docs/ai-gateway/models-and-providers/web-search#using-ai-gateway-search-tools-with-chat-completions
      yield* badVendor(
        "vercel/forced-server",
        "chat.vercel.search",
        { ...input, tool_choice: { type: "function", function: { name } } },
        "Choose auto or required.",
        "tool_choice",
        vercel,
      );
    }
  }
}
