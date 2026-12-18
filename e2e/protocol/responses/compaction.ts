import { json, live, request, signal, type Obj } from "../contract";
import { type Plan, responsesTarget, same, single } from "../examples";
import { openaiError } from "../fixtures/errors";
import {
  astra,
  customItem,
  functionItem,
  item,
  outputMessage,
  respond,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import {
  answer,
  ask,
  developer,
  exampleParts,
  format,
  incremental,
  input,
  instruction,
  invalid,
  jsonPieces,
  lookup,
  proof,
  result,
  sample,
  sequence,
  simple,
  text,
  timeTool,
  user,
} from "./common";
import { picture, toolMedia, videoSource } from "./media";
import {
  changes,
  encrypted,
  high,
  requestSettings,
  stateless,
  update,
  useSchema,
} from "./reasoning";
import { http } from "./state";

const reasoningUsage = {
  input_tokens: 3225,
  input_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
  output_tokens: 424,
  output_tokens_details: { reasoning_tokens: 395 },
  total_tokens: 3649,
};
export const compactPath = "/v1/responses/compact";
export const compacted = {
  type: "compaction",
  id: "cmp_pier",
  encrypted_content: "gAAAAABfZW5jcnlwdGVkX2NvbXBhY3Rpb24=",
};
const explicitRecord = {
  ...compacted,
  id: "cmp_trigger",
  encrypted_content: "gAAAAABfc3VtbWFyeV90cmlnZ2Vy",
};
const standaloneRecord = {
  ...compacted,
  id: "cmp_independent",
  encrypted_content: "gAAAAABfc3RhbmRhbG9uZQ==",
};
export const merged = {
  type: "configuration_update",
  id: "cfg_merged",
  reasoning: { effort: "high" },
  text: { format },
};
export const trigger = { type: "compaction_trigger" };
export const automatic = [{ type: "compaction", compact_threshold: 1000 }];
export const longText = "Departure 09:35, return 18:10, berth 7.\n".repeat(185);
export const longContext = [developer(longText), user(), answer("msg_big")];
export const extraTools = {
  type: "additional_tools",
  role: "developer",
  tools: [timeTool],
};
export const summaryControl = { ...stateless, ...requestSettings };
export const windowItems = [
  {
    type: "message",
    id: "msg_kept",
    role: "user",
    status: "completed",
    content: [text("Use the schedule.")],
  },
  standaloneRecord,
  answer("msg_recent"),
];

export function summaryObject(output: Obj[] = windowItems, extra: Obj = {}) {
  return {
    id: "cmp_window",
    object: "response.compaction",
    created_at: 1_798_000_100,
    output,
    usage: reasoningUsage,
    safety_identifier: null,
    ...extra,
  };
}

export function compactItem(progress = true, record = compacted) {
  return item(
    record,
    { type: "compaction", id: record.id, encrypted_content: "" },
    progress
      ? [{ type: "response.compaction.compacting", item_id: record.id }]
      : [],
  );
}

const question = user("Check the new information.");
const refreshed = update({ reasoning: { effort: "high" }, text: { format } });
const choice = { type: "function", name: timeTool.name };
const call = functionItem("fc_restored", "call_restored", timeTool.name, [
  '{"port":"nor',
  'th"}',
]);
const useTool = live(signal("nor", "arguments"), signal("th", "arguments"));

function* threshold(): Plan {
  for (const [tag, settings] of Object.entries({
    zero: {
      context_management: [{ type: "compaction", compact_threshold: 999 }],
    },
    empty: { context_management: [] },
    unknown: { context_management: [{ type: "discard" }] },
  }))
    // Sources checked 2026-12-18 · resp.compact.auto
    // https://developers.openai.com/api/docs/guides/compaction
    yield* invalid(
      "compaction/invalid-" + tag,
      "resp.compact.auto",
      ask(settings),
      "context_management",
      "The compaction threshold must be at least 1000 and use a supported entry.",
    );
  for (const [tag, context_management] of Object.entries({
    unset: [{ type: "compaction" }],
    nullable: [{ type: "compaction", compact_threshold: null }],
    disabled: null,
    below: [{ type: "compaction", compact_threshold: 200000 }],
  }))
    // Sources checked 2026-12-18 · resp.compact.auto
    // https://developers.openai.com/api/docs/guides/compaction
    yield* simple(
      "compaction/" + tag,
      "resp.compact.auto",
      ask({ context_management }),
    );
  yield* thresholdCompactionMerged();
  const survive = responses(
    input([...longContext, extraTools, high, question], {
      ...requestSettings,
      store: true,
      context_management: automatic,
    }),
    [
      compactItem(),
      item({ ...high, id: "cfg_kept" }),
      outputMessage(exampleParts),
    ],
    proof,
    {
      id: "resp_server_compacted",
      common: requestSettings,
      usage: reasoningUsage,
    },
  );
  const after = responses(
    input([user("Another trip.")], {
      previous_response_id: "resp_server_compacted",
      ...requestSettings,
      tool_choice: choice,
      store: true,
    }),
    [call],
    useTool,
    {
      common: {
        ...requestSettings,
        previous_response_id: "resp_server_compacted",
      },
    },
  );
  // Sources checked 2026-12-18 · resp.compact.auto
  // https://developers.openai.com/api/docs/guides/compaction
  yield* sequence("compaction/stored", "resp.compact.auto", [survive, after]);
  // Sources checked 2026-12-18 · resp.compact.auto
  // https://developers.openai.com/api/docs/guides/compaction
  yield* invalid(
    "compaction/unavailable-choice",
    "resp.compact.auto",
    input([compacted, question], {
      ...stateless,
      tool_choice: { type: "function", name: "not_declared" },
    }),
    "tool_choice",
    "Unknown function.",
  );
}

function* thresholdCompactionMerged(): Plan {
  const options = { ...summaryControl, context_management: automatic };
  for (const progress of [true, false]) {
    const body = input(
      [...longContext, extraTools, high, useSchema, question],
      options,
    );
    const wire = responses(
      body,
      [
        compactItem(progress),
        item(merged),
        outputMessage(jsonPieces, "msg_schema", { phase: "final_answer" }),
      ],
      live("North", "hour"),
      { common: requestSettings, usage: reasoningUsage },
    );
    // Sources checked 2026-12-18 · resp.compact.auto
    // https://developers.openai.com/api/docs/guides/compaction
    yield* sample("compaction/merged-" + progress, "resp.compact.auto", wire);
    if (progress)
      // Sources checked 2026-12-18 · resp.stream.terminal
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      yield* incremental("compaction/progress", "resp.stream.terminal", wire);
  }
  const plain = input([...longContext, extraTools, question], options);
  // Sources checked 2026-12-18 · resp.compact.auto
  // https://developers.openai.com/api/docs/guides/compaction
  yield* sample(
    "compaction/restored-call",
    "resp.compact.auto",
    responses(plain, [compactItem(), call], useTool, {
      common: requestSettings,
      usage: reasoningUsage,
    }),
  );
  for (const [tag, records] of Object.entries({
    retained: [compacted, merged],
    prior: [
      ...longContext,
      extraTools,
      high,
      useSchema,
      question,
      compacted,
      merged,
    ],
  })) {
    const body = input(
      [
        ...records,
        outputMessage(jsonPieces, "msg_schema", { phase: "final_answer" }).full,
        user("Check the north route."),
      ],
      { ...summaryControl, tool_choice: choice },
    );
    // Sources checked 2026-12-18 · resp.compact.auto
    // https://developers.openai.com/api/docs/guides/compaction
    yield* sample(
      "compaction/after-" + tag,
      "resp.compact.auto",
      responses(body, [call], useTool, { common: requestSettings }),
    );
  }
  const other = {
    ...compacted,
    id: "cmp_second",
    encrypted_content: "gAAAAABfbmV4dF9zdW1tYXJ5",
  };
  // Sources checked 2026-12-18 · resp.compact.auto
  // https://developers.openai.com/api/docs/guides/compaction
  yield* sample(
    "compaction/second",
    "resp.compact.auto",
    responses(
      input([compacted, user(longText)], options),
      [compactItem(true, other), call],
      useTool,
      {
        usage: reasoningUsage,
      },
    ),
  );
}

function* explicit(): Plan {
  const body = input(
    [...longContext, extraTools, high, useSchema, trigger],
    summaryControl,
  );
  const before = responses(
    body,
    [compactItem(true, explicitRecord)],
    { control: "no-output" },
    { common: requestSettings, usage: reasoningUsage, id: "resp_trigger" },
  );
  // Sources checked 2026-12-18 · resp.compact.trigger
  // https://developers.openai.com/api/docs/guides/compaction
  yield* sample(
    "compaction/trigger",
    "resp.compact.trigger",
    before,
    responsesAPI,
    "An explicit trigger returns only a compaction item. No summary text is available to witness.",
  );
  for (const style of ["additional", "root"]) {
    const newTool = style === "additional" ? [extraTools] : [];
    const tools = style === "root" ? [timeTool] : [];
    const body = input([explicitRecord, refreshed, ...newTool, question], {
      ...summaryControl,
      tools,
      tool_choice: choice,
    });
    // Sources checked 2026-12-18 · resp.compact.trigger
    // https://developers.openai.com/api/docs/guides/compaction
    yield* sample(
      "compaction/trigger-restore-" + style,
      "resp.compact.trigger",
      responses(body, [call], useTool, { common: requestSettings }),
    );
  }
  const stored = responses(
    { ...body, store: true },
    [compactItem(true, explicitRecord)],
    { control: "no-output" },
    { id: "resp_manual", common: requestSettings, usage: reasoningUsage },
  );
  const next = respond(
    input([refreshed, question], {
      previous_response_id: "resp_manual",
      tools: [timeTool],
      ...requestSettings,
    }),
    jsonPieces,
    { common: { ...requestSettings, previous_response_id: "resp_manual" } },
  );
  // Sources checked 2026-12-18 · resp.compact.trigger
  // https://developers.openai.com/api/docs/guides/compaction
  yield* sequence("compaction/manual-chain", "resp.compact.trigger", [
    stored,
    next,
  ]);
  // Sources checked 2026-12-18 · resp.compact.trigger
  // https://developers.openai.com/api/docs/guides/compaction
  yield* invalid(
    "compaction/trigger-too-soon",
    "resp.compact.trigger",
    input([...changes, trigger, question]),
    "input",
    "The compaction trigger must be last.",
  );
}

function* standalone(): Plan {
  const first = user("Use the schedule.");
  const earlier = [
    first,
    developer("Additional route details.\n" + longText),
    encrypted,
    lookup("window"),
    result("window", toolMedia),
    answer("msg_recent"),
  ];
  const options = {
    prompt_cache_key: "route/" + "p".repeat(58),
    prompt_cache_options: { mode: "implicit", ttl: "30m" },
    service_tier: "default",
    safety_identifier: "s".repeat(128),
    tools: [timeTool],
    image: { context_compression: "enabled" },
    instructions: instruction,
    reasoning: { effort: "low" },
  };
  // Sources checked 2026-12-18 · resp.compact.standalone
  // https://developers.openai.com/api/reference/resources/responses/methods/compact
  // https://developers.openai.com/api/docs/guides/compaction
  yield single(
    "responses/compact/full",
    "resp.compact.standalone",
    http,
    same(
      request(compactPath, input(earlier, options)),
      json(
        summaryObject(windowItems, {
          service_tier: "default",
          image: options.image,
          safety_identifier: options.safety_identifier,
        }),
      ),
    ),
  );
  // Sources checked 2026-12-18 · resp.update
  // https://developers.openai.com/api/docs/guides/reasoning
  // https://developers.openai.com/api/docs/guides/compaction
  yield* sample(
    "compaction/whole-window",
    "resp.update",
    respond(
      input([...windowItems, refreshed, question], {
        ...summaryControl,
        tools: [timeTool],
      }),
      jsonPieces,
      {
        common: requestSettings,
      },
    ),
    responsesAPI,
    "Preserve the entire window from the separate compact call, then restore settings and append fresh input.",
  );
  yield* standaloneResponsesCompact();
  const { tools, history, meta } = videoSource("client");
  // Sources checked 2026-12-18 · resp.compact.standalone
  // https://developers.openai.com/api/reference/resources/responses/methods/compact
  // https://developers.openai.com/api/docs/guides/compaction
  yield single(
    "responses/compact/pending",
    "resp.compact.standalone",
    http,
    same(
      request(compactPath, input([...history, meta], { tools })),
      openaiError(
        "json",
        "Submit the pending client result before compaction.",
        "input",
      ),
    ),
  );
  const toolScreenshot = result("window", [picture]);
  // Sources checked 2026-12-18 · resp.compact.standalone
  // https://developers.openai.com/api/reference/resources/responses/methods/compact
  // https://developers.openai.com/api/docs/guides/compaction
  yield single(
    "responses/compact/screenshot",
    "resp.compact.standalone",
    http,
    same(
      request(
        compactPath,
        input([first, lookup("window"), toolScreenshot], {
          tools: [timeTool],
          image: { context_compression: "disabled" },
        }),
      ),
      json(
        summaryObject([compacted], {
          image: { context_compression: "disabled" },
        }),
      ),
    ),
  );
}

function* standaloneResponsesCompact(): Plan {
  const parameters = {
    implicit: { previous_response_id: "resp_compact_me", input: [question] },
    prior: { previous_response_id: "resp_compact_me" },
    nullable: {
      input: [user(), answer("msg_prev")],
      tools: null,
      prompt_cache_options: null,
      safety_identifier: null,
      instructions: null,
      reasoning: null,
      service_tier: null,
    },
  };
  for (const [tag, values] of Object.entries(parameters)) {
    // Sources checked 2026-12-18 · resp.compact.standalone
    // https://developers.openai.com/api/reference/resources/responses/methods/compact
    // https://developers.openai.com/api/docs/guides/compaction
    yield single(
      "responses/compact/" + tag,
      "resp.compact.standalone",
      http,
      same(
        request(compactPath, { model: astra, ...values }),
        json(summaryObject([compacted])),
      ),
    );
  }
  for (const prompt_cache_retention of ["24h", "in_memory"]) {
    // Sources checked 2026-12-18 · resp.compact.standalone
    // https://developers.openai.com/api/reference/resources/responses/methods/compact
    // https://developers.openai.com/api/docs/guides/compaction
    yield single(
      "responses/compact/legacy-" + prompt_cache_retention,
      "resp.compact.standalone",
      responsesTarget("gpt-5.4", "json"),
      same(
        request(
          compactPath,
          input(longContext, { prompt_cache_retention }, "gpt-5.4"),
        ),
        json(summaryObject([compacted])),
      ),
    );
  }
  const attempts = [
    ["explicit", { input: [...changes, useSchema, question] }, "input"],
    [
      "inherited",
      { previous_response_id: "resp_includes_update" },
      "previous_response_id",
    ],
    [
      "lifetime",
      { input: longContext, prompt_cache_options: { ttl: "12h" } },
      "prompt_cache_options.ttl",
    ],
    [
      "key-limit",
      { input: longContext, prompt_cache_key: "s".repeat(65) },
      "prompt_cache_key",
    ],
    [
      "safety-limit",
      { input: longContext, safety_identifier: "s".repeat(129) },
      "safety_identifier",
    ],
  ] as const;
  for (const [tag, extra, field] of attempts)
    // Sources checked 2026-12-18 · resp.compact.standalone
    // https://developers.openai.com/api/reference/resources/responses/methods/compact
    // https://developers.openai.com/api/docs/guides/compaction
    yield single(
      "responses/compact/invalid-" + tag,
      "resp.compact.standalone",
      http,
      same(
        request(compactPath, { model: astra, ...extra }),
        openaiError("json", "Invalid compact input.", field),
      ),
    );
  for (const execution of ["server", "client"] as const) {
    const { tools, history, meta, metaResult } = videoSource(execution);
    // Sources checked 2026-12-18 · resp.compact.standalone
    // https://developers.openai.com/api/reference/resources/responses/methods/compact
    // https://developers.openai.com/api/docs/guides/compaction
    yield single(
      "responses/compact/video-" + execution,
      "resp.compact.standalone",
      http,
      same(
        request(compactPath, input([...history, meta, metaResult], { tools })),
        json(summaryObject([compacted])),
      ),
    );
  }
}

export function* compaction(): Plan {
  yield* threshold();
  yield* explicit();
  yield* standalone();
  yield* declarations();
}

function* declarations(): Plan {
  const cap = "resp.compact.auto";
  const custom = { type: "custom", name: "lookup_raw" };
  const scoped = {
    type: "namespace",
    name: "routes",
    description: "Example times.",
    tools: [timeTool],
  };
  const search = {
    type: "tool_search",
    execution: "client",
    description: "Find route tools.",
    parameters: {
      type: "object",
      properties: { goal: { type: "string" } },
      required: ["goal"],
    },
  };
  const extra = { ...extraTools, tools: [custom, scoped, search] };
  const settings = { ...stateless, context_management: automatic, store: true };
  const initial = responses(
    input([...longContext, extra, question], settings),
    [compactItem(), outputMessage(exampleParts, "msg_pre")],
    proof,
    { id: "resp_additions", usage: reasoningUsage },
  );
  const continuation = { store: true, previous_response_id: "resp_additions" };
  const selected = input([user("Ask for another departure.")], {
    ...continuation,
    tool_choice: { type: "custom", name: custom.name },
  });
  const customWire = responses(
    selected,
    [customItem("ctc_new", "call_raw", custom.name, ["Pier", " 47"])],
    live(signal("Pier", "arguments"), signal("47", "arguments")),
    { id: "resp_custom", common: continuation },
  );
  // Sources checked 2026-12-18 · resp.compact.auto
  // https://developers.openai.com/api/docs/guides/compaction
  yield* sequence("compaction/restored-custom", cap, [initial, customWire]);
  const scopedCall = functionItem(
    "fc_scope",
    "call_scope",
    timeTool.name,
    ['{"port":"nor', 'th"}'],
    {
      namespace: scoped.name,
    },
  );
  const found = responses(
    input([user("Ask the port.")], {
      ...continuation,
      tool_choice: {
        type: "allowed_tools",
        mode: "required",
        tools: [
          { type: "function", namespace: scoped.name, name: timeTool.name },
        ],
      },
    }),
    [scopedCall],
    useTool,
    { id: "resp_namespace", common: continuation },
  );
  // Sources checked 2026-12-18 · resp.compact.auto
  // https://developers.openai.com/api/docs/guides/compaction
  yield* sequence("compaction/restored-namespace", cap, [initial, found]);
  const issued = {
    type: "tool_search_call",
    execution: "client",
    call_id: "call_restore",
    id: "ts_restored",
    status: "completed",
    arguments: { goal: "Find a departure function." },
  };
  const tools = [{ ...timeTool, defer_loading: true }];
  const reply = {
    type: "tool_search_output",
    execution: "client",
    call_id: issued.call_id,
    status: "completed",
    tools,
  };
  const requestSearch = responses(
    input([question], continuation),
    [item(issued)],
    { control: "terminal-only" },
    { id: "resp_discovery", common: continuation },
  );
  const loaded = responses(
    input([reply], { previous_response_id: "resp_discovery" }),
    [call],
    useTool,
    {
      id: "resp_tool",
      common: { previous_response_id: "resp_discovery" },
    },
  );
  // Sources checked 2026-12-18 · resp.compact.auto
  // https://developers.openai.com/api/docs/guides/compaction
  yield* sequence(
    "compaction/restored-search",
    cap,
    [initial, requestSearch, loaded],
    "A client search call is one atomic record. Verify the arguments of the loaded function on the last turn.",
  );
  yield* declarationsCompaction(cap);
}

function* declarationsCompaction(cap: string): Plan {
  for (const [kind, earlier] of Object.entries({
    explicit: explicitRecord,
    standalone: standaloneRecord,
  })) {
    // Sources checked 2026-12-18 · resp.compact.trigger
    // https://developers.openai.com/api/docs/guides/compaction
    yield* invalid(
      "compaction/" + kind + "-forgot-declaration",
      "resp.compact.trigger",
      input([earlier, question], { ...stateless, tool_choice: choice }),
      "tool_choice",
      "Redeclare the function after manual compaction.",
    );
  }
  const restored = {
    type: "mcp",
    server_label: "ports",
    server_url: "https://ports.example.invalid/mcp",
    require_approval: "always",
  };
  // Sources checked 2026-12-18 · resp.compact.auto
  // https://developers.openai.com/api/docs/guides/compaction
  yield* simple(
    "compaction/refreshed-mcp",
    cap,
    input([compacted, question], {
      ...stateless,
      tools: [{ ...restored, authorization: "synthetic-renewed" }],
    }),
    { common: { tools: [restored] } },
  );
  for (const execution of ["server", "client"] as const) {
    const { tools, reference } = videoSource(execution);
    // Sources checked 2026-12-18 · resp.video.client resp.video.server
    // https://developers.openai.com/api/docs/guides/tools-video-understanding
    yield* simple(
      "compaction/redeclare-video-" + execution,
      "resp.video." + execution,
      input(
        [
          standaloneRecord,
          user([reference, text("Read the last frame again.")]),
        ],
        { ...stateless, tools },
      ),
    );
  }
}
