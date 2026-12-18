import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import {
  type Block,
  textBlock,
  toolBlock,
  wholeBlock,
} from "../fixtures/messages";
import { pdf } from "../fixtures/media";
import {
  assistantTurn,
  beta,
  bill,
  body,
  call,
  cases,
  content,
  failure,
  lastOpus,
  opus,
  phrase,
  plain,
  sonnet,
  sse,
  tool,
  toolInput,
  toolResult,
  user,
  words,
} from "./common";

export const direct = { type: "direct" };
export const searchTool = {
  type: "web_search_20250305",
  name: "web_search",
  max_uses: 4,
};
export const searchId = "srvtoolu_search1";
export const query = { query: "north ferry schedule" };
export const searchCall = {
  type: "server_tool_use",
  id: searchId,
  name: "web_search",
  input: query,
  caller: direct,
};
export const url = "https://harbor.invalid/trains";
export const webResult = {
  type: "web_search_result",
  url,
  title: "Friday schedule",
  page_age: "December 17, 2026",
  encrypted_content: "ZGVwYXJ0dXJlcy1lbmNyeXB0ZWQ=",
};
export const searchResult = {
  type: "web_search_tool_result",
  tool_use_id: searchId,
  caller: direct,
  content: [webResult],
};
export const webCitation = {
  type: "web_search_result_location",
  url,
  title: webResult.title,
  encrypted_index: "RW5jcnlwdGVkSW5kZXg=",
  cited_text: "09:35 North pier",
};
export const searchGate = live(signal("north", "arguments"), "09:35");

export function serverUse(
  id: string,
  name: string,
  input: Obj,
  steps = [JSON.stringify(input)],
  extra: Obj = {},
): Block {
  return toolBlock(id, name, input, steps, {
    type: "server_tool_use",
    caller: direct,
    ...extra,
  });
}

export const startSearch = () => serverUse(searchId, "web_search", query);
const cited = () => textBlock(words, [webCitation]);

export function webUsage(
  web_search_requests: number,
  web_fetch_requests: number,
) {
  const server_tool_use = { web_search_requests, web_fetch_requests };
  return {
    usage: bill(2176, 66, { server_tool_use }),
    startUsage: bill(103, 1),
    deltaUsage: { input_tokens: 2176, output_tokens: 66, server_tool_use },
  };
}

function* search(): Plan {
  const cap = "msg.server.search";
  for (const date of ["20250305", "20260209", "20260318"]) {
    const tool = {
      type: "web_search_" + date,
      name: "web_search",
      max_uses: 3,
      allowed_domains: ["harbor.invalid"],
      user_location: {
        type: "approximate",
        country: "TW",
        city: "Taipei",
        region: "Taipei",
        timezone: "Asia/Taipei",
      },
      allowed_callers: ["direct"],
      ...(date === "20260318" ? { response_inclusion: "full" } : {}),
    };
    const request = body({ tools: [tool] });
    const wire = content(
      request,
      [startSearch(), wholeBlock(searchResult), cited()],
      searchGate,
      webUsage(1, 0),
    );
    // Sources checked 2026-12-18 · msg.server.search msg.citations
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-search-tool
    // https://platform.claude.com/docs/en/build-with-claude/citations
    yield* cases("server/search-" + date, cap + " msg.citations", wire);
    if (date === "20260318") {
      const delayed = content(
        request,
        [startSearch(), wholeBlock(searchResult), cited()],
        phrase,
        webUsage(1, 0),
      );
      delayed.events.splice(4, 0, { type: "ping" });
      delayed.fragment = true;
      // Sources checked 2026-12-18 · msg.stream.server live.content
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      // https://platform.claude.com/docs/en/build-with-claude/streaming
      // https://aistudio.google.com/api-reference/generate-content
      yield* sse(
        "stream/atomic-search",
        "msg.stream.server live.content",
        delayed,
      );
    }
  }
  const block = { ...searchTool, blocked_domains: ["private.invalid"] };
  const noResults = { ...searchResult, content: [] };
  // Sources checked 2026-12-18 · msg.server.search
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-search-tool
  yield* cases(
    "server/search-empty",
    cap,
    content(
      body({ tools: [block] }),
      [
        startSearch(),
        wholeBlock(noResults),
        textBlock(["No schedule", " was found."]),
      ],
      live("No schedule", "found"),
      webUsage(1, 0),
    ),
  );
  // Sources checked 2026-12-18 · msg.server.search
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-search-tool
  yield* failure(
    "server/search-domains",
    cap,
    body({ tools: [{ ...block, allowed_domains: ["harbor.invalid"] }] }),
    "Choose allowed_domains or blocked_domains.",
  );
  // Sources checked 2026-12-18 · msg.server.search
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-search-tool
  yield* failure(
    "server/search-inclusion-old",
    cap,
    body({ tools: [{ ...searchTool, response_inclusion: "excluded" }] }),
    "Unsupported result visibility on this version.",
  );
  for (const error_code of [
    "invalid_tool_input",
    "unavailable",
    "max_uses_exceeded",
    "too_many_requests",
    "query_too_long",
    "request_too_large",
  ]) {
    const error = {
      ...searchResult,
      content: { type: "web_search_tool_result_error", error_code },
    };
    // Sources checked 2026-12-18 · msg.server.search
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-search-tool
    yield* cases(
      "server/search-error-" + error_code,
      cap,
      content(
        body({ tools: [searchTool] }),
        [
          startSearch(),
          wholeBlock(error),
          textBlock(["Search", " did not complete."]),
        ],
        live("Search", "complete"),
        webUsage(1, 0),
      ),
    );
  }
}

const fetchId = "srvtoolu_fetched";
const fetchCall = () => serverUse(fetchId, "web_fetch", { url });
const fetchTool = { type: "web_fetch_20260318", name: "web_fetch" };
const source = {
  type: "text",
  media_type: "text/plain",
  data: "North pier at 09:35.",
};
const pdfSource = { type: "base64", media_type: "application/pdf", data: pdf };
const fetchRequest = { role: "user", content: "Read " + url };

function fetched(pdf: boolean) {
  return {
    type: "web_fetch_tool_result",
    caller: direct,
    tool_use_id: fetchId,
    content: {
      type: "web_fetch_result",
      url,
      retrieved_at: "2026-12-17T00:00:00Z",
      content: {
        type: "document",
        source: pdf ? pdfSource : source,
        title: "North",
        citations: { enabled: true },
      },
    },
  };
}

function* fetches(): Plan {
  const cap = "msg.server.fetch";
  const only = {
    type: "only",
    tools: [{ type: "tool_reference", name: tool.name }],
  };
  const except = {
    type: "except",
    tools: [{ type: "tool_reference", name: "web_search" }],
  };
  for (const date of ["20250910", "20260209", "20260309", "20260318"])
    for (const pdf of [true, false]) {
      const policy = {
        type: "web_fetch_" + date,
        name: "web_fetch",
        max_uses: 2,
        max_content_tokens: 12000,
        allowed_callers: ["direct"],
        citations: { enabled: true },
        url_sources: {
          user_input: { type: "all" },
          client_tool_results: only,
          server_tool_results: except,
        },
        ...(pdf
          ? { blocked_domains: ["other.invalid"] }
          : { allowed_domains: ["harbor.invalid"] }),
        ...(date >= "20260309" ? { use_cache: !pdf } : {}),
        ...(date === "20260318" ? { response_inclusion: "full" } : {}),
      };
      const citation = {
        type: pdf ? "page_location" : "char_location",
        document_index: 0,
        document_title: "North",
        file_id: null,
        cited_text: "North pier",
        ...(pdf
          ? { start_page_number: 1, end_page_number: 2 }
          : { start_char_index: 0, end_char_index: 10 }),
      };
      const input = body({
        tools: [policy, tool, searchTool],
        messages: [fetchRequest],
      });
      // Sources checked 2026-12-18 · msg.server.fetch msg.citations
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-fetch-tool
      // https://platform.claude.com/docs/en/build-with-claude/citations
      yield* cases(
        "server/fetch-" + date + (pdf ? "-pdf" : "-text"),
        cap + " msg.citations",
        content(
          input,
          [fetchCall(), wholeBlock(fetched(pdf)), textBlock(words, [citation])],
          phrase,
          webUsage(0, 1),
        ),
      );
    }
  for (const error_code of [
    "invalid_tool_input",
    "url_too_long",
    "url_not_allowed",
    "url_not_in_prior_context",
    "url_not_accessible",
    "unsupported_content_type",
    "too_many_requests",
    "max_uses_exceeded",
    "unavailable",
    "content_too_large",
  ]) {
    const config =
      error_code === "url_not_in_prior_context"
        ? {
            user_input: { type: "none" },
            client_tool_results: { type: "none" },
            server_tool_results: { type: "none" },
          }
        : {
            user_input: { type: "all" },
            client_tool_results: { type: "all" },
            server_tool_results: { type: "all" },
          };
    const policy = {
      ...fetchTool,
      allowed_callers: ["direct"],
      url_sources: config,
    };
    const result = {
      type: "web_fetch_tool_result",
      tool_use_id: fetchId,
      caller: direct,
      content: { type: "web_fetch_tool_result_error", error_code },
    };
    // Sources checked 2026-12-18 · msg.server.fetch
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-fetch-tool
    yield* cases(
      "server/fetch-error-" + error_code,
      cap,
      content(
        body({ tools: [policy], messages: [fetchRequest] }),
        [fetchCall(), wholeBlock(result), textBlock(["Page", " unavailable."])],
        live("Page", "unavailable"),
        webUsage(0, 1),
      ),
    );
  }
  // Sources checked 2026-12-18 · msg.server.fetch
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-fetch-tool
  yield* failure(
    "server/fetch-old-cache",
    cap,
    body({
      tools: [{ ...fetchTool, type: "web_fetch_20260209", use_cache: false }],
    }),
    "This version has no cache option.",
  );
}

function* toolLookup(): Plan {
  const cap = "msg.server.lookup";
  const deferred = { ...tool, defer_loading: true };
  const reference = { type: "tool_reference", tool_name: tool.name };
  const result = {
    type: "tool_search_tool_result",
    tool_use_id: "srvtoolu_lookup",
    content: {
      type: "tool_search_tool_search_result",
      tool_references: [reference],
    },
  };
  for (const [mode, queryKey, term, max] of [
    ["bm25", "query", "sail ferry", 500],
    ["regex", "pattern", "sail.*", 200],
  ] as const) {
    const name = "tool_search_tool_" + mode;
    const lookup = (input: Obj) => serverUse(result.tool_use_id, name, input);
    for (const version of [name, name + "_20251119"]) {
      const start = lookup({ [queryKey]: term });
      const client = toolBlock(call.id, call.name, call.input, toolInput);
      const tools = [{ type: version, name }, deferred];
      // Sources checked 2026-12-18 · msg.server.lookup
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
      yield* cases(
        "server/lookup-" + version,
        cap,
        content(
          body({ tools }),
          [start, wholeBlock(result), client],
          live(signal("sail", "arguments"), signal("north", "arguments")),
          { stop: "tool_use" },
        ),
      );
      // Sources checked 2026-12-18 · msg.server.lookup
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
      yield* cases(
        "server/lookup-replay-" + version,
        cap,
        plain(
          body({
            tools,
            messages: [
              user,
              assistantTurn([start.full, result, call]),
              toolResult(),
            ],
          }),
        ),
      );
    }
    const input = body({
      tools: [{ type: name + "_20251119", name }, deferred],
    });
    for (const limit of [1, 10000]) {
      const start = lookup({ [queryKey]: "x".repeat(max), limit });
      const none = {
        ...result,
        content: { ...result.content, tool_references: [] },
      };
      // Sources checked 2026-12-18 · msg.server.lookup
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
      yield* cases(
        "server/lookup-" + mode + "-limit-" + limit,
        cap,
        content(
          input,
          [
            start,
            wholeBlock(none),
            textBlock(["No match", " in the catalog."]),
          ],
          live("match", "catalog"),
        ),
      );
    }
    for (const error_code of [
      "invalid_tool_input",
      "unavailable",
      "too_many_requests",
      "execution_time_exceeded",
    ]) {
      const start = lookup({
        [queryKey]:
          error_code === "invalid_tool_input" ? "x".repeat(max + 1) : term,
      });
      const output = {
        ...result,
        content: {
          type: "tool_search_tool_result_error",
          error_code,
          error_message: "Lookup failed.",
        },
      };
      // Sources checked 2026-12-18 · msg.server.lookup
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
      yield* cases(
        "server/lookup-" + mode + "-error-" + error_code,
        cap,
        content(
          input,
          [start, wholeBlock(output), textBlock(["Unavailable", " for now."])],
          live("Unavailable", "now"),
        ),
        undefined,
        error_code === "execution_time_exceeded"
          ? "SDK enum probe only. The guide currently reports a timeout as unavailable."
          : undefined,
      );
    }
  }
}

function* advisor(): Plan {
  const cap = "msg.server.advisor";
  const api = beta("advisor-tool-2026-03-01");
  const use = () => serverUse("srvtoolu_advisor", "advisor", {});
  const definition = {
    type: "advisor_20260301",
    name: "advisor",
    max_uses: 2,
    max_tokens: 1024,
    caching: { type: "ephemeral", ttl: "5m" },
  };
  const outer = (value: Obj) =>
    wholeBlock({
      type: "advisor_tool_result",
      tool_use_id: "srvtoolu_advisor",
      content: value,
    });
  for (const model of [opus, lastOpus])
    for (const stop_reason of ["end_turn", "max_tokens"]) {
      const advice =
        model === opus
          ? { type: "advisor_result", text: "Check the end time.", stop_reason }
          : {
              type: "advisor_redacted_result",
              encrypted_content: "c3ludGhldGljLWFkdmljZQ==",
              stop_reason,
            };
      const iterations = advisorIterationsSetup(model, stop_reason);
      const blocks = [
        textBlock(["Reviewing", " the schedule."]),
        use(),
        outer(advice),
        textBlock(words),
      ];
      // Sources checked 2026-12-18 · msg.server.advisor msg.usage
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/advisor-tool
      // https://platform.claude.com/docs/en/api/messages/create
      // https://platform.claude.com/docs/en/api/beta/messages/create
      yield* cases(
        "server/advisor-" + model + "-" + stop_reason,
        cap + " msg.usage",
        content(
          body({ tools: [{ ...definition, model }] }),
          blocks,
          live("Reviewing", "09:35"),
          {
            usage: bill(1077, 52, { iterations }),
            startUsage: bill(347, 1),
            deltaUsage: { input_tokens: 1077, output_tokens: 52, iterations },
          },
        ),
        api,
      );
    }
  for (const error_code of [
    "max_uses_exceeded",
    "prompt_too_long",
    "too_many_requests",
    "overloaded",
    "unavailable",
    "execution_time_exceeded",
    "model_not_found",
  ]) {
    const error = outer({ type: "advisor_tool_result_error", error_code });
    // Sources checked 2026-12-18 · msg.server.advisor
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/advisor-tool
    yield* cases(
      "server/advisor-error-" + error_code,
      cap,
      content(
        body({ tools: [{ ...definition, model: opus }] }),
        [use(), error, textBlock(["No advice", " available."])],
        live("advice", "available"),
      ),
      api,
    );
  }
  // Sources checked 2026-12-18 · msg.server.advisor
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/advisor-tool
  yield* failure(
    "server/advisor-small",
    cap,
    body({ tools: [{ ...definition, model: opus, max_tokens: 1023 }] }),
    "Advisor max_tokens must be at least 1024.",
    api,
  );
  // Sources checked 2026-12-18 · msg.server.advisor
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/advisor-tool
  yield* failure(
    "server/advisor-order",
    cap,
    body({ tools: [{ ...definition, model: sonnet }] }, opus),
    "Select a supported advisor for the executor.",
    api,
  );
}

function advisorIterationsSetup(model: string, stop_reason: string) {
  const iteration = {
    cache_creation: null,
    cache_creation_input_tokens: 0,
    cache_read_input_tokens: 0,
  };
  const iterations = [
    {
      ...iteration,
      type: "message",
      input_tokens: 347,
      output_tokens: 15,
      model: sonnet,
    },
    {
      ...iteration,
      type: "advisor_message",
      model,
      input_tokens: 2920,
      output_tokens: stop_reason === "max_tokens" ? 1024 : 821,
    },
    {
      ...iteration,
      type: "message",
      input_tokens: 730,
      output_tokens: 37,
      model: sonnet,
    },
  ];
  return iterations;
}

function* mixed(): Plan {
  const cap = "msg.server.loop";
  const tools = [searchTool, tool];
  const client = toolBlock(call.id, call.name, call.input, toolInput);
  const request = body({ tools });
  const blocks = [startSearch(), wholeBlock(searchResult), client];
  const clientGate = live(
    signal("nor", "arguments", 2),
    signal("th", "arguments", 2),
  );
  // Sources checked 2026-12-18 · msg.server.loop
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
  yield* cases(
    "server/server-then-client",
    cap,
    content(request, blocks, clientGate, {
      stop: "tool_use",
      ...webUsage(1, 0),
    }),
  );
  const history = [
    user,
    assistantTurn([searchCall, searchResult, call]),
    toolResult(),
  ];
  // Sources checked 2026-12-18 · msg.server.loop
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
  yield* cases(
    "server/client-answered",
    cap,
    plain(body({ tools, messages: history })),
  );
  const outstanding = serverUse("srvtoolu_pending", "web_search", {
    query: "return boat",
  });
  const before = [
    startSearch(),
    wholeBlock(searchResult),
    textBlock(["Index", " read."]),
    outstanding,
  ];
  // Sources checked 2026-12-18 · msg.server.loop msg.stops
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
  // https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons
  yield* cases(
    "server/pause",
    cap + " msg.stops",
    content(request, before, live("Index", "read"), {
      stop: "pause_turn",
      ...webUsage(1, 0),
    }),
  );
  // Sources checked 2026-12-18 · msg.server.loop
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
  yield* cases(
    "server/resume",
    cap,
    content(
      body({
        tools,
        messages: [
          user,
          assistantTurn([
            searchCall,
            searchResult,
            { type: "text", text: "Index read." },
            outstanding.full,
          ]),
        ],
      }),
      [
        wholeBlock({ ...searchResult, tool_use_id: "srvtoolu_pending" }),
        cited(),
      ],
      phrase,
      webUsage(1, 0),
    ),
  );
  yield* pendingToolResults();
}
function* pendingToolResults(): Plan {
  const tools = [searchTool, tool];
  const client = toolBlock(call.id, call.name, call.input, toolInput);
  const request = body({ tools });
  const pending = "msg.server.pending";
  // Sources checked 2026-12-18 · msg.server.pending
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
  yield* cases(
    "server/pending",
    pending,
    content(
      request,
      [startSearch(), client],
      live(signal("ferry", "arguments"), signal("north", "arguments", 1)),
      {
        stop: "tool_use",
      },
    ),
  );
  // Sources checked 2026-12-18 · msg.server.pending
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
  yield* cases(
    "server/resolve-pending",
    pending,
    content(
      body({
        tools,
        messages: [user, assistantTurn([searchCall, call]), toolResult()],
      }),
      [wholeBlock(searchResult), cited()],
      phrase,
      webUsage(1, 0),
    ),
  );
  // Sources checked 2026-12-18 · msg.server.pending
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
  yield* failure(
    "server/unrequested-result",
    pending,
    body({
      tools,
      messages: [
        user,
        assistantTurn([searchCall, call]),
        toolResult([
          { type: "tool_result", tool_use_id: searchId, content: "fake" },
          { type: "tool_result", tool_use_id: call.id, content: "ok" },
        ]),
      ],
    }),
    "Do not answer a server tool with a client result.",
  );
}

export function* serverTools(): Plan {
  yield* search();
  yield* fetches();
  yield* toolLookup();
  yield* advisor();
  yield* mixed();
}
