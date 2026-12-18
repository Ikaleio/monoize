import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import { png, pngURI } from "../fixtures/media";
import {
  assistant,
  item,
  outputMessage,
  outputText,
  responses,
} from "../fixtures/responses";
import {
  answer,
  ask,
  exampleParts,
  incremental,
  input,
  invalid,
  proof,
  sample,
  simple,
  user,
} from "./common";
import { stateless } from "./reasoning";

export function toolUsage(num_requests: number, image_gen?: Obj) {
  return {
    web_search: { num_requests },
    image_gen: image_gen ?? {
      input_tokens: 0,
      input_tokens_details: { image_tokens: 0, text_tokens: 0 },
      output_tokens: 0,
      total_tokens: 0,
    },
  };
}

const page = "https://example.invalid/north";
const alternate = "https://sample.invalid/return?leg=2";
const note = [
  {
    type: "url_citation",
    start_index: 0,
    end_index: 5,
    url: page,
    title: "港口",
  },
  {
    type: "url_citation",
    start_index: 7,
    end_index: 12,
    url: alternate,
    title: "Return service",
  },
];
const location = {
  type: "approximate",
  city: "New York",
  region: "New York",
  country: "US",
  timezone: "America/New_York",
};
const search = {
  type: "search",
  queries: ["north pier timetable", "return sailings"],
};
const textResult = {
  type: "text_result",
  title: "Departures",
  snippet: "Leaves the north pier.",
  url: page,
};
const picture = {
  type: "image_result",
  caption: "Board",
  image_url: page + ".jpg",
  source_website_url: page,
  thumbnail_url: page + "-small.jpg",
  image_width: 1000,
  image_height: 750,
  thumbnail_width: 128,
  thumbnail_height: 96,
};
const noCaption = {
  type: "image_result",
  image_url: alternate + "&size=original",
  source_website_url: alternate,
  thumbnail_url: null,
  caption: null,
};
const sources = [page, alternate, "https://archive.example.invalid/board"].map(
  (url) => ({ type: "url", url }),
);
const webCall = {
  type: "web_search_call",
  status: "completed",
  id: "ws_origin",
  action: { ...search, sources },
};
const webTool = { type: "web_search" };
const includes = ["web_search_call.results", "web_search_call.action.sources"];
const summary = assistant("msg_sources", [
  outputText(["North", ". ", "South"], note),
]);
const citationProof = live("North", "South");

function progress(type: string, item_id: string, stages: string[]) {
  return stages.map((stage) => ({
    type: "response." + type + "." + stage,
    item_id,
  }));
}
const searching = (full: Obj, id: string) =>
  item(
    full,
    {
      id,
      type: full.type,
      action: { type: "search" },
      status: "in_progress",
      results: null,
    },
    progress("web_search_call", id, ["in_progress", "searching", "completed"]),
  );

function* webSearch(): Plan {
  const cap = "resp.tool.web";
  const results = "resp.tool.webResults resp.include";
  for (const type of [
    "web_search",
    "web_search_2025_08_26",
    "web_search_preview",
    "web_search_preview_2025_03_11",
  ]) {
    for (const search_context_size of ["low", "medium", "high"]) {
      const preview = type.startsWith("web_search_preview");
      const tool = {
        type,
        search_context_size,
        user_location: location,
        ...(preview
          ? {}
          : { external_web_access: search_context_size !== "low" }),
      };
      const tool_choice = preview ? { type } : "required";
      const body = ask({
        tools: [tool],
        tool_choice,
        include: ["web_search_call.action.sources"],
      });
      const action = preview
        ? { type: "search", query: "north pier", sources }
        : webCall.action;
      // Sources checked 2026-12-18 · resp.tool.web resp.tool.webResults resp.include
      // https://developers.openai.com/api/docs/guides/tools-web-search
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      yield* sample(
        "web/" + type + "-" + search_context_size,
        cap + " " + results,
        responses(
          body,
          [searching({ ...webCall, action }, webCall.id), summary],
          citationProof,
          {
            complete: { tool_usage: toolUsage(1) },
          },
        ),
      );
    }
  }
  yield* webSearchKind();
  yield* webSearchWsOpen(cap, results);
}

function* webSearchWsOpen(cap: string, results: string): Plan {
  const filters = {
    allowed_domains: ["example.invalid", "sample.invalid"],
    blocked_domains: ["old.example.invalid"],
  };
  for (const return_token_budget of ["default", "unlimited"]) {
    const tool = {
      ...webTool,
      filters,
      external_web_access: true,
      return_token_budget,
    };
    const chosen = ask({
      tools: [tool],
      include: includes,
      reasoning: { effort: "high" },
      max_tool_calls: 5,
    });
    const items = [
      searching(
        {
          ...webCall,
          results: [textResult, { type: "text_result", url: alternate }],
        },
        webCall.id,
      ),
      searching(
        {
          ...webCall,
          id: "ws_open",
          action: { type: "open_page", url: page },
          results: [textResult],
        },
        "ws_open",
      ),
      searching(
        {
          ...webCall,
          id: "ws_find",
          action: { type: "find_in_page", pattern: "pier", url: page },
          results: [],
        },
        "ws_find",
      ),
      summary,
    ];
    const wire = responses(chosen, items, citationProof, {
      common: { max_tool_calls: 5 },
      complete: { tool_usage: toolUsage(1) },
    });
    // Sources checked 2026-12-18 · resp.tool.web resp.tool.webResults resp.include resp.web.filters resp.usage
    // https://developers.openai.com/api/docs/guides/tools-web-search
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "web/budget-" + return_token_budget,
      cap + " " + results + " resp.web.filters resp.usage",
      wire,
    );
    if (return_token_budget === "unlimited")
      // Sources checked 2026-12-18 · resp.stream.hosted
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      yield* incremental("web/progress", "resp.stream.hosted", wire);
  }
  yield* webSearchWebPictures(cap, results);
  for (const [tag, value] of Object.entries({
    filters,
    return_token_budget: "default",
  })) {
    // Sources checked 2026-12-18 · resp.tool.web
    // https://developers.openai.com/api/docs/guides/tools-web-search
    yield* invalid(
      "web/preview-rejection-" + tag,
      cap,
      ask({ tools: [{ type: "web_search_preview", [tag]: value }] }),
      "tools[0]." + tag,
      "The preview tool does not implement this option.",
    );
  }
  for (const status of ["failed", "incomplete"]) {
    const call = {
      ...webCall,
      status,
      results: null,
      action: { type: "open_page", url: null },
    };
    // Sources checked 2026-12-18 · resp.tool.web
    // https://developers.openai.com/api/docs/guides/tools-web-search
    yield* sample(
      "web/" + status,
      cap,
      responses(
        ask({ tools: [webTool] }),
        [item(call), outputMessage(["No source", " was available."])],
        live("source", "available"),
        { complete: { tool_usage: toolUsage(0) } },
      ),
    );
  }
}

function* webSearchWebPictures(cap: string, results: string): Plan {
  for (const caption of [true, false, null]) {
    const image_settings = { caption, max_results: 2 };
    const kinds = caption ? ["image", "text"] : ["image"];
    const tool = { ...webTool, image_settings, search_content_types: kinds };
    const data = caption
      ? [textResult, picture, noCaption]
      : [noCaption, { ...picture, caption: null }];
    const call = { ...webCall, results: data };
    // Sources checked 2026-12-18 · resp.tool.web resp.tool.webResults resp.include
    // https://developers.openai.com/api/docs/guides/tools-web-search
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "web/pictures-" + caption,
      cap + " " + results,
      responses(
        ask({ tools: [tool], include: includes }),
        [searching(call, call.id), summary],
        citationProof,
        {
          complete: { tool_usage: toolUsage(1) },
        },
      ),
    );
  }
  // Sources checked 2026-12-18 · resp.tool.web
  // https://developers.openai.com/api/docs/guides/tools-web-search
  yield* invalid(
    "web/zero-images",
    cap,
    ask({
      tools: [
        {
          ...webTool,
          search_content_types: ["image"],
          image_settings: { max_results: 0 },
        },
      ],
    }),
    "tools[0].image_settings.max_results",
    "Use a positive image limit.",
  );
  for (const detailed of [false, true]) {
    const request = ask({
      tools: [webTool],
      ...(detailed ? { include: ["web_search_call.results"] } : {}),
    });
    // Sources checked 2026-12-18 · resp.tool.web resp.tool.webResults resp.include
    // https://developers.openai.com/api/docs/guides/tools-web-search
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "web/results-only-" + detailed,
      cap + " " + results,
      responses(
        request,
        [
          item({
            ...webCall,
            action: search,
            ...(detailed ? { results: [textResult] } : {}),
          }),
          outputMessage(exampleParts),
        ],
        proof,
      ),
    );
  }
  const replay = { ...webCall, results: [textResult] };
  // Sources checked 2026-12-18 · resp.tool.webResults resp.include
  // https://developers.openai.com/api/docs/guides/tools-web-search
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "web/manual-replay",
    results,
    input([user(), replay, summary.full, user("Compare the citations.")], {
      ...stateless,
      tools: [webTool],
    }),
  );
  const legacy = {
    type: "web_search_preview",
    search_content_types: ["text"],
    external_web_access: false,
  };
  // Sources checked 2026-12-18 · resp.tool.web
  // https://developers.openai.com/api/docs/guides/tools-web-search
  yield* simple(
    "web/preview-ignored",
    cap,
    ask({ tools: [legacy] }),
    undefined,
    "This preview tool can ignore the access flag. Transport still preserves it.",
  );
}

function* webSearchKind(): Plan {
  for (const kind of ["allowed_domains", "blocked_domains"]) {
    const list = Array.from(
      { length: 101 },
      (_, i) => "ferry-" + i + ".example.invalid",
    );
    for (const length of [1, 100]) {
      const filters = { [kind]: list.slice(0, length) };
      // Sources checked 2026-12-18 · resp.web.filters
      // https://developers.openai.com/api/docs/guides/tools-web-search
      yield* simple(
        "web/" + kind + "-" + length,
        "resp.web.filters",
        ask({ tools: [{ ...webTool, filters }] }),
      );
    }
    // Sources checked 2026-12-18 · resp.web.filters
    // https://developers.openai.com/api/docs/guides/tools-web-search
    yield* invalid(
      "web/" + kind + "-101",
      "resp.web.filters",
      ask({ tools: [{ ...webTool, filters: { [kind]: list } }] }),
      "tools[0].filters." + kind,
      "Specify up to 100 domains.",
    );
  }
}

function* fileSearch(): Plan {
  const tag = "resp.tool.files";
  const base = {
    type: "file_search",
    vector_store_ids: ["vs_ports", "vs_routes"],
  };
  const { filters, content, include, entries, call } = fileSearchFiltersSetup();
  for (const [ranker, max_num_results, embedding_weight, text_weight] of [
    ["auto", 50, 0.7, 0.3],
    ["default-2024-11-15", 1, 1, 0],
    ["auto", 10, 0, 1],
  ] as const) {
    const ranking_options = {
      ranker,
      score_threshold: 0.42,
      hybrid_search: { embedding_weight, text_weight },
    };
    const tool = { ...base, filters, max_num_results, ranking_options };
    const search = item(
      { ...call, results: entries.slice(0, max_num_results) },
      { ...call, status: "in_progress", queries: [], results: null },
      progress("file_search_call", call.id, [
        "in_progress",
        "searching",
        "completed",
      ]),
    );
    const wire = responses(
      ask({ tools: [tool], tool_choice: { type: "file_search" }, include }),
      [search, content],
      live("Pier", "four"),
    );
    // Sources checked 2026-12-18 · resp.tool.files resp.include resp.tool.selection
    // https://developers.openai.com/api/docs/guides/tools-file-search
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "files/ranking-" + max_num_results,
      tag + " resp.include resp.tool.selection",
      wire,
    );
    if (max_num_results === 50)
      // Sources checked 2026-12-18 · resp.stream.hosted
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      yield* incremental("files/stages", "resp.stream.hosted", wire);
  }
  for (const [kind, fields] of Object.entries({
    omitted: {},
    none: { results: [] },
    null: { results: null },
    unknownAttributes: { results: [{ ...entries[0], attributes: null }] },
    failed: { status: "failed", results: null },
    interrupted: { status: "incomplete", results: [entries[0]] },
  })) {
    // Sources checked 2026-12-18 · resp.tool.files
    // https://developers.openai.com/api/docs/guides/tools-file-search
    yield* sample(
      "files/results-" + kind,
      tag,
      responses(
        ask({
          tools: [{ ...base, filters: null }],
          ...(kind === "omitted" ? {} : { include }),
        }),
        [item({ ...call, ...fields }), outputMessage(exampleParts)],
        proof,
      ),
    );
  }
  for (const [name, bad] of Object.entries({
    few: { max_num_results: 0 },
    many: { max_num_results: 51 },
    low: { ranking_options: { score_threshold: -0.1 } },
    high: { ranking_options: { score_threshold: 1.1 } },
    empty: {
      ranking_options: {
        hybrid_search: { embedding_weight: 0, text_weight: 0 },
      },
    },
    negative: {
      ranking_options: {
        hybrid_search: { embedding_weight: -1, text_weight: 1 },
      },
    },
  }))
    // Sources checked 2026-12-18 · resp.tool.files
    // https://developers.openai.com/api/docs/guides/tools-file-search
    yield* invalid(
      "files/invalid-" + name,
      tag,
      ask({ tools: [{ ...base, ...bad }] }),
      "tools[0]",
      "Invalid file search configuration.",
    );
  // Sources checked 2026-12-18 · resp.tool.files
  // https://developers.openai.com/api/docs/guides/tools-file-search
  yield* simple(
    "files/history",
    tag,
    input(
      [
        user(),
        { ...call, results: entries },
        content.full,
        user("Which document?"),
      ],
      {
        ...stateless,
        tools: [base],
      },
    ),
  );
}

function fileSearchFiltersSetup() {
  const filters = {
    type: "and",
    filters: [
      { type: "eq", key: "published", value: true },
      { type: "ne", key: "direction", value: "unknown" },
      {
        type: "or",
        filters: [
          { type: "gt", key: "revision", value: 1 },
          { type: "gte", key: "distance", value: 0.25 },
          { type: "lt", key: "year", value: 2030 },
          { type: "lte", key: "price", value: 10 },
        ],
      },
      { type: "in", key: "region", value: ["east", "west"] },
      { type: "nin", key: "zone", value: [2, 8] },
    ],
  };
  const citation = {
    type: "file_citation",
    file_id: "file-map",
    index: 4,
    filename: "map.txt",
  };
  const content = assistant("msg_file", [
    outputText(["Pier", " four"], [citation]),
  ]);
  const include = ["file_search_call.results"];
  const entries = [
    {
      file_id: "file-map",
      filename: "map.txt",
      attributes: {
        region: "east",
        published: true,
        zone: 4,
        direction: "out",
        revision: 2,
      },
      score: 0.978,
      text: "Pier four.\n",
    },
    {
      file_id: "file-board",
      filename: "码头.txt",
      attributes: {
        region: "west",
        published: true,
        zone: 1,
        direction: "in",
        price: 6,
      },
      score: 0.523,
      text: "North",
    },
  ];
  const call = {
    type: "file_search_call",
    id: "fs_sample",
    queries: ["north ferry", "schedule"],
    status: "completed",
  };
  return { filters, content, include, entries, call };
}

export const disabled = { type: "disabled" };
export const allowed = {
  type: "allowlist",
  allowed_domains: ["public.example.invalid", "board.example.invalid"],
  domain_secrets: [
    {
      domain: "board.example.invalid",
      name: "BOARD_KEY",
      value: "synthetic-only",
    },
  ],
};

function* interpreter(): Plan {
  const tag = "resp.tool.code";
  const id = "ci_timetable";
  const container_id = "cntr_sample";
  const pieces = [
    "value = 7",
    "\nprint(value)\nfrom PIL import Image\n",
    'open("/mnt/data/table.tsv", "w").write("value\\n7\\n")\n',
    'display(Image.new("RGB", (128, 128), "blue"))\n',
  ];
  const code = pieces.join("");
  const citation = {
    type: "container_file_citation",
    start_index: 0,
    end_index: 5,
    filename: "table.tsv",
    container_id,
    file_id: "cfile_table",
  };
  const body = assistant("msg_report", [
    outputText(["Table", " attached."], [citation]),
  ]);
  const full = {
    id,
    type: "code_interpreter_call",
    container_id,
    code,
    status: "completed",
    outputs: [
      { type: "logs", logs: "7\n" },
      { type: "image", url: pngURI(png(1, 128)) },
    ],
  };
  const added = { ...full, outputs: null, code: null, status: "in_progress" };
  const events = [
    ...progress(full.type, id, ["in_progress"]),
    ...pieces.map((delta) => ({
      type: "response.code_interpreter_call_code.delta",
      item_id: id,
      delta,
    })),
    { type: "response.code_interpreter_call_code.done", item_id: id, code },
    ...progress(full.type, id, ["interpreting", "completed"]),
  ];
  const include = ["code_interpreter_call.outputs"];
  const tool_choice = { type: "code_interpreter" };
  const list: Record<string, Obj | string> = { referenced: container_id };
  for (const memory_limit of ["1g", "4g", "16g", "64g"])
    list[memory_limit] = {
      type: "auto",
      memory_limit,
      file_ids: ["file-first", "file-second"],
      network_policy: memory_limit === "4g" ? allowed : disabled,
    };
  for (const [tag, container] of Object.entries(list)) {
    const tool = { type: "code_interpreter", container };
    const wire = responses(
      ask({ tools: [tool], tool_choice, include }),
      [item(full, added, events), body],
      live(signal("value", "code"), signal("print", "code")),
    );
    // Sources checked 2026-12-18 · resp.tool.code resp.include resp.tool.selection
    // https://developers.openai.com/api/docs/guides/tools-code-interpreter
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "code/" + tag,
      "resp.tool.code resp.include resp.tool.selection",
      wire,
    );
    if (tag === "4g")
      // Sources checked 2026-12-18 · resp.stream.hosted
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      yield* incremental("code/stages", "resp.stream.hosted", wire);
  }
  const tool = { type: "code_interpreter", container: container_id };
  for (const [key, attrs] of Object.entries({
    failed: { status: "failed", outputs: null },
    incomplete: { status: "incomplete", code: null, outputs: [] },
    unavailable: { outputs: null },
  }))
    // Sources checked 2026-12-18 · resp.tool.code
    // https://developers.openai.com/api/docs/guides/tools-code-interpreter
    yield* sample(
      "code/" + key,
      tag,
      responses(
        ask({ tools: [tool] }),
        [
          item({ ...full, ...attrs }),
          outputMessage(["Processing", " report."]),
        ],
        live("Processing", "report"),
      ),
    );
  // Sources checked 2026-12-18 · resp.tool.code
  // https://developers.openai.com/api/docs/guides/tools-code-interpreter
  yield* simple(
    "code/replay",
    tag,
    input(
      [
        user(),
        full,
        body.full,
        user("Repeat once."),
        answer("msg_last"),
        user("Name the output."),
      ],
      {
        ...stateless,
        tools: [tool],
      },
    ),
  );
}

export function* researchTools(): Plan {
  yield* webSearch();
  yield* fileSearch();
  yield* interpreter();
}
