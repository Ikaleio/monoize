import { both, live, type Obj } from "../contract";
import { type Plan } from "../examples";
import { chat, chatChunk, choice } from "../fixtures/chat";
import { rejected } from "../fixtures/failure";
import { imageURI } from "../fixtures/media";
import {
  answer,
  messageInput,
  messages,
  textBlock,
  wholeBlock,
} from "../fixtures/messages";
import {
  assistant,
  item,
  itemEvents,
  numbered,
  outputText,
  respond,
  responseInput,
  responses,
} from "../fixtures/responses";
import { badVendor, vendorQuestion } from "./vendors";
import {
  model,
  read,
  selected,
  prior,
  webChat,
  readCall,
  serverUsage,
  dsChat,
  profile,
  finalText,
  annotation,
  deep,
  url,
  web,
  source,
  page,
  off,
  counts,
  serverId,
  msgTools,
  dsMessages,
  readBlock,
  resultBlock,
  msgMeta,
  webCounts,
  title,
  active,
  readItem,
  pro,
  dsResponses,
  respCommon,
  respAPI,
  signature,
  msgUsage,
} from "./deepseek-common";

export function* webCases(): Plan {
  const success = vendorQuestion(
    model,
    { tools: [read], title: { enabled: true }, thinking: selected },
    prior.content,
  );
  const readWire = webChat(success, readCall, serverUsage, true);
  // Sources checked 2026-12-18 · chat.deepseek.web ds.web ds.title
  // https://api-docs.deepseek.com/guides/web_tools/
  // https://api-docs.deepseek.com/guides/conversation_title/
  yield* dsChat("signed-read", "chat.deepseek.web ds.web ds.title", readWire);
  // Sources checked 2026-12-18 · chat.deepseek.events
  // https://api-docs.deepseek.com/guides/web_tools/
  yield* dsChat(
    "signed-events",
    "chat.deepseek.events",
    { ...readWire, fragment: true },
    { ...profile, modes: ["sse"] },
  );
  yield* webCasesReplaySignature();
  for (const code of ["url_not_accessible", "url_not_allowed", "unavailable"]) {
    const failed = {
      index: 0,
      type: read.type,
      action: readCall.action,
      id: serverId,
      kind: readCall.kind,
      status: "failed",
      error: { code },
    };
    const wire = webChat(success, failed, counts, true);
    const summary = {
      server_tool_calls: [
        { index: 0, reasoning_content: "Find a timetable.", calls: [failed] },
      ],
    };
    wire.result.choices = [
      {
        index: 0,
        finish_reason: "stop",
        logprobs: null,
        message: {
          role: "assistant",
          ...summary,
          content: "No page available.",
          reasoning_content: "No page.",
        },
      },
    ];
    wire.events.splice(
      -4,
      4,
      chatChunk(model, [choice({ reasoning_content: "No page." })]),
      chatChunk(model, [choice({ content: "No page" })]),
      chatChunk(model, [choice({ content: " available." })]),
      chatChunk(model, [choice(summary, "stop")]),
    );
    wire.gate = live("No page", "available");
    // Sources checked 2026-12-18 · chat.deepseek.web ds.title
    // https://api-docs.deepseek.com/guides/web_tools/
    // https://api-docs.deepseek.com/guides/conversation_title/
    yield* dsChat(
      "web/fetch-" + code,
      "chat.deepseek.web ds.title",
      deep(wire, counts, true),
    );
  }
  for (const [param, option] of Object.entries({
    web_search_options: {},
    response_format: { type: "json_object" },
    logprobs: true,
    top_logprobs: 1,
    tool_choice: { type: "function", function: { name: read.type } },
  }))
    // Sources checked 2026-12-18 · chat.deepseek.web
    // https://api-docs.deepseek.com/guides/web_tools/
    yield* badVendor(
      "deepseek/web/reject-" + param,
      "chat.deepseek.web",
      { ...success, [param]: option },
      "Invalid parameter for web tools.",
      param,
      profile,
    );
}

function* webCasesReplaySignature(): Plan {
  const replay = {
    model,
    tools: [read],
    messages: [
      prior,
      {
        role: "assistant",
        content: finalText.join(""),
        annotations: [annotation],
        reasoning_content: "Read the time.",
        server_tool_calls: [
          {
            index: 0,
            reasoning_content: "Find a timetable.",
            calls: [readCall],
          },
        ],
      },
      { role: "user", content: "What is the date?" },
    ],
  };
  // Sources checked 2026-12-18 · chat.deepseek.web ds.title
  // https://api-docs.deepseek.com/guides/web_tools/
  // https://api-docs.deepseek.com/guides/conversation_title/
  yield* dsChat(
    "replay-signature",
    "chat.deepseek.web ds.title",
    deep(chat(replay)),
  );
  const actions: [string, Obj][] = [
    ["search", { type: "search", queries: ["rail", "train"] }],
    ["deep_search", { type: "search", queries: ["train"] }],
    ["image_search", { type: "search", queries: [] }],
    ["deep_image_search", { type: "search", queries: [] }],
    ["deep_search", { type: "open_page", url }],
    ["deep_search", { type: "find_in_page", url, pattern: "09:35" }],
  ];
  for (const [kind, action] of actions) {
    const enabled = kind.startsWith("deep");
    const image = kind.includes("image");
    const searched = action.type === "search";
    const call = {
      index: 0,
      type: web.type,
      id: "srvtoolu_s_00_bbb95fc0e419446ab632c1519bbb59f5",
      kind,
      action,
      status: "completed",
      ...(searched
        ? {
            sources: [
              {
                ...source,
                ...(image
                  ? { image_url: "https://example.invalid/map.png" }
                  : {}),
              },
            ],
          }
        : {
            page: {
              ...page,
              title: action.type === "find_in_page" ? null : page.title,
              published_at: source.published_at,
            },
          }),
    };
    const body = vendorQuestion(
      model,
      {
        tools: [web],
        thinking: enabled ? selected : off,
        title: { enabled: true },
      },
      image
        ? [
            { type: "image_url", image_url: { url: imageURI } },
            { type: "text", text: "Find this." },
          ]
        : "Find trains.",
    );
    const usage =
      action.type === "find_in_page"
        ? counts
        : {
            ...counts,
            server_tool_use: {
              tool_search:
                searched && !image ? (action.queries as string[]).length : 0,
              tool_fetch: searched ? 0 : 1,
              tool_image_search: image ? 1 : 0,
            },
          };
    // Sources checked 2026-12-18 · chat.deepseek.web
    // https://api-docs.deepseek.com/guides/web_tools/
    yield* dsChat(
      "web/" + kind + "-" + action.type,
      "chat.deepseek.web",
      webChat(body, call, usage, enabled),
    );
  }
}

export function* webVariants(): Plan {
  const cite = {
    type: "web_search_result_location",
    url,
    title: page.title,
    encrypted_index: "",
    cited_text: finalText.join(""),
  };
  const m = messageInput(
    prior.content,
    { tools: msgTools, thinking: off, title: { enabled: true } },
    model,
  );
  // Sources checked 2026-12-18 · ds.web ds.title
  // https://api-docs.deepseek.com/guides/web_tools/
  // https://api-docs.deepseek.com/guides/conversation_title/
  yield* dsMessages(
    "read",
    "ds.web ds.title",
    messages(
      m,
      [
        wholeBlock(readBlock),
        wholeBlock(resultBlock),
        textBlock(finalText, [cite]),
      ],
      live("北站", "09:35"),
      {
        ...msgMeta,
        usage: webCounts,
        deltaUsage: webCounts,
        complete: { title },
        delta: { title },
      },
    ),
  );
  // Sources checked 2026-12-18 · ds.web ds.title
  // https://api-docs.deepseek.com/guides/web_tools/
  // https://api-docs.deepseek.com/guides/conversation_title/
  yield* dsMessages(
    "read-history",
    "ds.web ds.title",
    answer(
      {
        model,
        tools: msgTools,
        messages: [
          prior,
          {
            role: "assistant",
            content: [
              readBlock,
              resultBlock,
              { type: "text", text: finalText.join(""), citations: [cite] },
            ],
          },
          active,
        ],
      },
      ["Board", " today."],
      msgMeta,
    ),
  );
  yield* webVariantsReadHistory();
  for (const [tag, parameters] of Object.entries({
    oldParent: { previous_response_id: "resp_absent" },
    incompatible: { tools: [web, { type: "web_search" }] },
    format: { text: { format: { type: "json_object" } } },
    reference: { input: [{ type: "item_reference", id: "msg_old" }, active] },
    continuation: { input: [active, { role: "assistant", content: "Prefix" }] },
  }))
    // Sources checked 2026-12-18 · ds.web
    // https://api-docs.deepseek.com/guides/web_tools/
    yield* rejected(
      "chat/deepseek/responses/web-reject-" + tag,
      "ds.web",
      respAPI,
      responseInput(prior.content, { tools: [read], ...parameters }, model),
      { message: "Incompatible with web tools." },
      { modes: both, target: { dialect: "deepseek" } },
    );
}

function* webVariantsReadHistory(): Plan {
  for (const builtin of [false, true]) {
    const args = builtin
      ? { type: "search", queries: ["rail"] }
      : readItem.action;
    const id = builtin ? "ws_searchA" : serverId;
    const header = {
      type: "web_search_call",
      id,
      status: "in_progress",
      action: args,
      ...(builtin ? {} : { kind: "read_link" }),
    };
    const call = item(
      builtin
        ? {
            ...header,
            status: "completed",
            action: { ...args, sources: [{ type: "url", url }] },
          }
        : readItem,
      header,
      ["in_progress", "searching", "completed"].map((state) => ({
        type: "response.web_search_call." + state,
        item_id: id,
      })),
    );
    const body = responseInput(
      prior.content,
      {
        tools: builtin ? [{ type: "web_search" }] : [read],
        reasoning: { effort: "none" },
        ...(builtin ? {} : { title: { enabled: true } }),
      },
      builtin ? pro : model,
    );
    const note = { type: "url_citation", ...annotation.url_citation };
    // Sources checked 2026-12-18 · ds.web ds.title
    // https://api-docs.deepseek.com/guides/web_tools/
    // https://api-docs.deepseek.com/guides/conversation_title/
    yield* dsResponses(
      builtin ? "builtin" : "read",
      builtin ? "ds.web" : "ds.web ds.title",
      responses(
        body,
        [call, assistant("msg_train", [outputText(finalText, [note])])],
        live("北站", "09:35"),
        {
          common: respCommon,
          complete: builtin ? {} : { title },
          usage: {
            input_tokens: 289,
            input_tokens_details: { cached_tokens: 256 },
            output_tokens: 34,
            output_tokens_details: { reasoning_tokens: 0 },
            total_tokens: 323,
            server_tool_use: builtin
              ? { tool_search: 1, tool_fetch: 0 }
              : serverUsage.server_tool_use,
          },
        },
      ),
    );
  }
  // Sources checked 2026-12-18 · ds.web
  // https://api-docs.deepseek.com/guides/web_tools/
  yield* dsResponses(
    "read-history",
    "ds.web",
    respond(
      responseInput(
        [
          prior,
          readItem,
          {
            type: "message",
            role: "assistant",
            status: "completed",
            id: "msg_train",
            content: [
              {
                type: "output_text",
                text: finalText.join(""),
                annotations: [
                  { type: "url_citation", ...annotation.url_citation },
                ],
              },
            ],
          },
          active,
        ],
        { tools: [read] },
        model,
      ),
      ["Board", " today."],
      { common: respCommon },
    ),
  );
}

export function* parallelWeb(): Plan {
  const { query, a, first, second, last, chatWire } = parallelWebQuerySetup();
  const server_tool_use = {
    tool_search: 2,
    tool_fetch: 1,
    tool_image_search: 0,
  };
  // Sources checked 2026-12-18 · ds.web chat.deepseek.web
  // https://api-docs.deepseek.com/guides/web_tools/
  yield* dsChat(
    "web/ordered-steps",
    "ds.web chat.deepseek.web",
    deep(chatWire, { ...counts, server_tool_use }, true),
  );
  yield* parallelWebSearch(query, a);

  const items = [second, last].map((entry) => {
    const head = {
      type: "web_search_call",
      kind: entry.kind,
      id: entry.id,
      action: entry.action,
      status: "in_progress",
    };
    return item(
      {
        ...head,
        status: entry.status,
        ...("error" in entry ? { error: entry.error } : { page: entry.page }),
      },
      head,
      ["in_progress", "searching", "completed"].map((value) => ({
        type: "response.web_search_call." + value,
        item_id: entry.id,
      })),
    );
  });
  const lookup = item(
    {
      type: "web_search_call",
      kind: first.kind,
      id: first.id,
      status: "completed",
      action: { ...first.action, sources: first.sources },
    },
    {
      type: "web_search_call",
      kind: first.kind,
      id: first.id,
      status: "in_progress",
      action: first.action,
    },
    ["in_progress", "searching", "completed"].map((stage) => ({
      type: "response.web_search_call." + stage,
      item_id: first.id,
    })),
  );
  const result = assistant("msg_next", [outputText(finalText)]);
  const response = responses(
    responseInput(active.content, { tools: [web] }, model),
    [lookup, ...items, result],
    live("北站", "09:35"),
    {
      common: respCommon,
      usage: {
        input_tokens: 289,
        output_tokens: 34,
        total_tokens: 323,
        input_tokens_details: { cached_tokens: 256 },
        output_tokens_details: { reasoning_tokens: 11 },
        server_tool_use,
      },
    },
  );
  const left = itemEvents(items[0], 1);
  const right = itemEvents(items[1], 2);
  response.events = numbered([
    ...response.events.slice(0, 2),
    ...itemEvents(lookup, 0),
    left[0],
    right[0],
    ...left.slice(1),
    ...right.slice(1),
    ...itemEvents(result, 3),
    response.events.at(-1)!,
  ]);
  // Sources checked 2026-12-18 · ds.web
  // https://api-docs.deepseek.com/guides/web_tools/
  yield* dsResponses("web-concurrent", "ds.web", response);
}

function parallelWebQuerySetup() {
  const query = ["train timetable", "north platform"];
  const a = "srvtoolu_ds_01_99340a8efcf642bda71806cd43ae755e";
  const b = "srvtoolu_ds_02_bea59ded7dd3411fa32bb2cf1ba37d37";
  const first = {
    index: 0,
    type: web.type,
    id: a,
    kind: "deep_search",
    status: "completed",
    action: { type: "search", queries: query },
    sources: [source],
  };
  const second = {
    index: 0,
    type: web.type,
    id: b,
    kind: "deep_search",
    status: "completed",
    action: { type: "open_page", url },
    page: { ...page, published_at: source.published_at },
  };
  const last = {
    index: 1,
    type: web.type,
    id: b + "2",
    kind: "deep_search",
    status: "failed",
    action: { type: "open_page", url: url + "/old" },
    error: { code: "unavailable" },
  };
  const steps = [
    { index: 0, reasoning_content: "Search.", calls: [first] },
    { index: 1, reasoning_content: "Open two pages.", calls: [second, last] },
  ];
  const tail = { server_tool_calls: steps, annotations: [annotation], title };
  const input = vendorQuestion(model, {
    tools: [web],
    thinking: selected,
    title: { enabled: true },
  });
  const chatWire = chat(input, finalText, {
    message: {
      role: "assistant",
      content: finalText.join(""),
      reasoning_content: "Answer.",
      ...tail,
    },
  });
  const emit = (delta: Obj, event?: Obj) =>
    chatChunk(model, [
      { ...choice(delta), ...(event ? { server_tool_event: event } : {}) },
    ]);
  chatWire.events = [
    emit({ role: "assistant" }),
    ...steps.flatMap((step) => [
      emit({ reasoning_content: step.reasoning_content }),
      emit({}, { type: "step_reasoning_done", step: step.index }),
      ...step.calls.map(({ index, type, id, kind, action }) =>
        emit(
          {},
          {
            type: "call_started",
            step: step.index,
            call: { index, id, type, kind, action },
          },
        ),
      ),
      ...step.calls.map((call) =>
        emit({}, { type: "call_completed", step: step.index, call }),
      ),
    ]),
    emit({ reasoning_content: "Answer." }),
    ...finalText.map((content) => emit({ content })),
    chatChunk(model, [choice(tail, "stop")]),
  ];
  return { query, a, first, second, last, chatWire };
}

function* parallelWebSearch(query: string[], a: string): Plan {
  for (const outcome of ["matched", "empty", "failure"]) {
    const search = {
      type: "server_tool_use",
      id: a,
      name: web.type,
      input: { action: "search", queries: query },
      caller: { type: "direct" },
      kind: "search",
    };
    const results =
      outcome === "failure"
        ? [{ type: "web_search_tool_result_error", error_code: "unavailable" }]
        : outcome === "empty"
          ? []
          : [
              {
                type: "web_search_result",
                title: source.title,
                url,
                encrypted_content: signature,
                page_age: source.published_at,
                site_name: source.site_name,
                site_icon: null,
                snippet: source.snippet,
              },
            ];
    const fetch = {
      type: "web_search_tool_result",
      tool_use_id: a,
      content: results,
      kind: "search",
    };
    const usage = {
      ...msgUsage,
      server_tool_use: {
        web_search_requests: 1,
        web_fetch_requests: 0,
        tool_search: outcome === "failure" ? 0 : 2,
        tool_fetch: 0,
        tool_image_search: 0,
      },
    };
    // Sources checked 2026-12-18 · ds.web
    // https://api-docs.deepseek.com/guides/web_tools/
    yield* dsMessages(
      "search-" + outcome,
      "ds.web",
      messages(
        {
          model,
          tools: [{ type: web.type, name: web.type }],
          messages: [active],
        },
        [
          wholeBlock(search),
          wholeBlock(fetch),
          textBlock(outcome === "matched" ? finalText : ["No", " results."]),
        ],
        outcome === "matched" ? live("北站", "09:35") : live("No", "results"),
        { ...msgMeta, usage, deltaUsage: usage },
      ),
    );
  }
}
