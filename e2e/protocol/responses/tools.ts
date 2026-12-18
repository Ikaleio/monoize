import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import {
  customItem,
  functionItem,
  itemEvents,
  numbered,
  outputMessage,
  respond,
  responses,
} from "../fixtures/responses";
import {
  answer,
  ask,
  follow,
  incremental,
  input,
  invalid,
  lookup,
  result,
  sample,
  sequence,
  simple,
  text,
  timeTool,
  user,
} from "./common";
import { picture, toolMedia } from "./media";
import { encrypted, stateless, update } from "./reasoning";

const free = {
  type: "custom",
  name: "draw_path",
  description: "Write a route in one line.",
};
const customChoice = { type: free.type, name: free.name };
const functionChoice = { type: timeTool.type, name: timeTool.name };
const namespace = {
  type: "namespace",
  name: "harbor",
  description: "Port information.",
  tools: [timeTool, free],
};
const root = { tools: [timeTool, free] };
const direct = { type: "direct" };
const args = ['{"port":"nor', 'th"}'];
const first = functionItem("fc_north", "call_north", timeTool.name, args);
const second = functionItem("fc_south", "call_south", timeTool.name, [
  '{"port":"sou',
  'th"}',
]);
const argument = (value: string, index?: number) =>
  signal(value, "arguments", index);
const gate = live(argument("nor"), argument("th"));
const path = customItem("ctc_path", "call_path", free.name, [
  "Pier 4",
  " → 船站\n",
]);
const pathProof = live(argument("Pier 4"), argument("船站"));
const response = (output: unknown) => ({
  type: "custom_tool_call_output",
  call_id: "call_path",
  output,
});
const choice = (mode: string, tools: Obj[]) => ({
  type: "allowed_tools",
  mode,
  tools,
});

function* functions(): Plan {
  const tag = "resp.tool.function";
  for (const strict of [true, false, null, undefined]) {
    const { strict: _strict, ...base } = timeTool;
    const tool = { ...base, ...(strict === undefined ? {} : { strict }) };
    // Sources checked 2026-12-18 · resp.tool.function
    // https://developers.openai.com/api/docs/guides/function-calling
    yield* sample(
      "function/strict-" + strict,
      tag,
      responses(ask({ tools: [tool] }), [first], gate, {
        common: {
          tools: [{ ...tool, strict: strict === undefined ? true : strict }],
        },
      }),
    );
  }
  for (const [label, mistake] of Object.entries({
    required: { required: [] },
    open: { additionalProperties: true },
  })) {
    // Sources checked 2026-12-18 · resp.tool.function
    // https://developers.openai.com/api/docs/guides/function-calling
    yield* invalid(
      "function/strict-invalid-" + label,
      tag,
      ask({
        tools: [
          {
            ...timeTool,
            parameters: { ...timeTool.parameters, ...mistake },
          },
        ],
      }),
      "tools[0].parameters",
      "The tool input does not satisfy strict schema requirements.",
    );
  }
  const incompatible = {
    type: "function",
    name: "map_any",
    parameters: {
      type: "object",
      properties: {},
      additionalProperties: { type: "integer" },
    },
  };
  // Sources checked 2026-12-18 · resp.tool.function
  // https://developers.openai.com/api/docs/guides/function-calling
  yield* simple(
    "function/strict-fallback",
    tag,
    ask({ tools: [incompatible] }),
    { common: { tools: [{ ...incompatible, strict: false }] } },
    "The provider cannot normalize this schema to strict mode. Its resolved value is explicit.",
  );
  const verbatim = functionItem(
    "fc_exact",
    "call_exact",
    timeTool.name,
    ['{\n  "port" : "北', '\\u5cb8\\n\\"A\\""  \n}'],
    { caller: direct, async: false },
  );
  // Sources checked 2026-12-18 · resp.tool.function
  // https://developers.openai.com/api/docs/guides/function-calling
  yield* sample(
    "function/raw-arguments",
    tag,
    responses(ask(root), [verbatim], live(argument("北"), argument("\\u5cb8"))),
  );
  yield* functionsNoArgs(tag);
}

function* functionsNoArgs(tag: string): Plan {
  const noParameters = {
    type: "function",
    name: "ping",
    parameters: null,
    strict: null,
    description: null,
  };
  const greeting = outputMessage(["Checking", " status."], "msg_ping", {
    phase: "commentary",
  });
  // Sources checked 2026-12-18 · resp.tool.function
  // https://developers.openai.com/api/docs/guides/function-calling
  yield* sample(
    "function/no-args",
    tag,
    responses(
      ask({ tools: [noParameters] }),
      [greeting, functionItem("fc_ping", "call_ping", "ping", ["{}"])],
      live("Checking", "status"),
    ),
  );
  const ordered = responses(
    ask({ ...root, parallel_tool_calls: true }),
    [first, second],
    live(argument("nor", 0), argument("sou", 1)),
  );
  // Sources checked 2026-12-18 · resp.tool.function
  // https://developers.openai.com/api/docs/guides/function-calling
  yield* sample("function/parallel", tag, ordered);
  const a = itemEvents(first, 0);
  const b = itemEvents(second, 1);
  const interleaved = [
    ...ordered.events.slice(0, 2),
    a[0],
    b[0],
    a[1],
    ...b.slice(1),
    ...a.slice(2),
    ordered.events.at(-1)!,
  ];
  // Sources checked 2026-12-18 · resp.stream.calls resp.stream.lifecycle
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental(
    "function/reverse-finish",
    "resp.stream.calls resp.stream.lifecycle",
    {
      ...ordered,
      events: numbered(interleaved),
      fragment: true,
    },
  );
  for (const [label, records] of Object.entries({
    normal: [result("north", "09:35"), result("south", "18:10")],
    reverse: [
      result("south", [text("Board B"), picture]),
      result("north", toolMedia),
    ],
    typed: [
      {
        ...result("north", "09:35"),
        id: "fco_north",
        status: "completed",
        name: timeTool.name,
        caller: direct,
      },
      { ...result("south", []), id: "fco_south", status: "incomplete" },
    ],
  }))
    // Sources checked 2026-12-18 · resp.tool.function
    // https://developers.openai.com/api/docs/guides/function-calling
    yield* simple(
      "function/outputs-" + label,
      tag,
      input([user(), encrypted, first.full, second.full, ...records], {
        ...root,
        ...stateless,
      }),
    );
  yield* functionsFunctionNamespace(tag);
}

function* functionsFunctionNamespace(tag: string): Plan {
  const id = "call_namespace";
  const named = functionItem("fc_namespace", id, timeTool.name, args, {
    namespace: namespace.name,
  });
  // Sources checked 2026-12-18 · resp.tool.function resp.tool.selection
  // https://developers.openai.com/api/docs/guides/function-calling
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample(
    "function/namespace",
    tag + " resp.tool.selection",
    responses(
      ask({
        tools: [namespace],
        tool_choice: choice("required", [
          { ...functionChoice, namespace: namespace.name },
        ]),
      }),
      [named],
      gate,
    ),
  );
  // Sources checked 2026-12-18 · resp.tool.function
  // https://developers.openai.com/api/docs/guides/function-calling
  yield* simple(
    "function/namespace-output",
    tag,
    input(
      [
        user(),
        named.full,
        {
          type: "function_call_output",
          call_id: id,
          name: timeTool.name,
          namespace: namespace.name,
          output: "09:35",
        },
      ],
      { tools: [namespace] },
    ),
  );
  const invalidArgs = functionItem(
    "fc_cut",
    "call_cut",
    timeTool.name,
    ['{"po', 'rt":"no'],
    {
      status: "incomplete",
    },
  );
  // Sources checked 2026-12-18 · resp.tool.function resp.incomplete
  // https://developers.openai.com/api/docs/guides/function-calling
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample(
    "function/truncated",
    tag + " resp.incomplete",
    responses(
      ask({ ...root, max_output_tokens: 16 }),
      [invalidArgs],
      live(argument("po"), argument("rt")),
      {
        status: "incomplete",
        incomplete: "max_output_tokens",
        usage: {
          input_tokens: 187,
          input_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
          output_tokens: 16,
          output_tokens_details: { reasoning_tokens: 11 },
          total_tokens: 203,
        },
      },
    ),
  );
  // Sources checked 2026-12-18 · resp.tool.function
  // https://developers.openai.com/api/docs/guides/function-calling
  yield* invalid(
    "function/foreign-call-id",
    tag,
    input([user(), first.full, result("other")], root),
    "input[2].call_id",
    "No call has the supplied ID.",
  );
}

function* custom(): Plan {
  const tag = "resp.tool.custom";
  const plain = responses(
    ask({ ...root, tool_choice: customChoice, parallel_tool_calls: false }),
    [path],
    pathProof,
  );
  // Sources checked 2026-12-18 · resp.tool.custom resp.tool.selection
  // https://developers.openai.com/api/docs/guides/function-calling
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample("custom/free", tag + " resp.tool.selection", plain);
  // Sources checked 2026-12-18 · resp.stream.calls
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental("custom/delta", "resp.stream.calls", plain);
  const explicit = { ...free, format: { type: "text" } };
  const other = customItem(
    "ctc_path",
    "call_path",
    free.name,
    ["Pier 4", " → 船站\n"],
    {
      namespace: namespace.name,
      caller: direct,
    },
  );
  const tools = [{ ...namespace, tools: [explicit] }];
  // Sources checked 2026-12-18 · resp.tool.custom
  // https://developers.openai.com/api/docs/guides/function-calling
  yield* sample(
    "custom/namespace",
    tag,
    responses(ask({ tools }), [other], pathProof),
  );
  for (const [tag, value] of Object.entries({
    text: "Route saved.\n",
    media: toolMedia,
    file: [{ type: "input_file", file_id: "file-saved" }],
  }))
    // Sources checked 2026-12-18 · resp.tool.custom
    // https://developers.openai.com/api/docs/guides/function-calling
    yield* simple(
      "custom/output-" + tag,
      "resp.tool.custom",
      input(
        [
          user(),
          other.full,
          { ...response(value), id: "ctco_saved", caller: direct },
        ],
        { tools },
      ),
    );
  for (const [syntax, definition] of [
    ["regex", "[A-Z]{2}-[0-9]{3}"],
    [
      "lark",
      'start: LETTERS "-" NUMBER\nLETTERS: /[A-Z]{2}/\nNUMBER: /[0-9]{3}/',
    ],
  ]) {
    const tool = { ...free, format: { type: "grammar", syntax, definition } };
    // Sources checked 2026-12-18 · resp.tool.custom
    // https://developers.openai.com/api/docs/guides/function-calling
    yield* sample(
      "custom/" + syntax,
      tag,
      responses(
        ask({ tools: [tool], tool_choice: customChoice }),
        [customItem("ctc_code", "call_code", tool.name, ["NW-", "047"])],
        live(argument("NW"), argument("047")),
      ),
    );
  }
}

function* choices(): Plan {
  const tag = "resp.tool.selection";
  for (const [name, tool_choice] of Object.entries({
    auto: "auto",
    required: "required",
    explicit: functionChoice,
    allowed: choice("auto", [functionChoice]),
    subset: choice("required", [functionChoice]),
    mixed: choice("required", [customChoice, functionChoice]),
  }))
    // Sources checked 2026-12-18 · resp.tool.selection
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "selection/" + name,
      tag,
      responses(
        ask({ ...root, tool_choice, parallel_tool_calls: false }),
        [first],
        gate,
      ),
    );
  // Sources checked 2026-12-18 · resp.tool.selection
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple("selection/none", tag, ask({ ...root, tool_choice: "none" }));
  // Sources checked 2026-12-18 · resp.tool.selection
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "selection/allowed-no-call",
    tag,
    ask({ ...root, tool_choice: choice("auto", [functionChoice]) }),
  );
  // Sources checked 2026-12-18 · resp.tool.selection
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* invalid(
    "selection/no-such-tool",
    tag,
    ask({ ...root, tool_choice: { type: "function", name: "missing" } }),
    "tool_choice",
    "The specified function is unavailable.",
  );
}

function* asynchronous(): Plan {
  const cap = "resp.tool.async";
  const config = { async: true, allowed_callers: ["direct"] };
  const tools = [
    { ...timeTool, ...config },
    { ...free, ...config },
  ];
  for (const isCustom of [false, true]) {
    const tag = isCustom ? "custom" : "function";
    const extra = { caller: direct, async: true };
    const call = isCustom
      ? customItem(
          "ctc_path",
          "call_path",
          free.name,
          ["Pier 4", " → 船站\n"],
          extra,
        )
      : functionItem("fc_north", "call_north", timeTool.name, args, extra);
    const marker = argument(isCustom ? "Pier 4" : "nor", 0);
    const pieces = ["I will report", " the result later."];
    const message = outputMessage(pieces, "msg_ack", { phase: "final_answer" });
    const started = responses(
      ask({ tools, ...stateless }),
      [call, message],
      live(marker, signal("later.", "text", 1)),
    );
    // Sources checked 2026-12-18 · resp.tool.async
    // https://developers.openai.com/api/docs/guides/async-tool-calling
    yield* sample("async/" + tag, cap, started);
    const output = isCustom ? response("Route map ready.") : result("north");
    // Sources checked 2026-12-18 · resp.tool.async
    // https://developers.openai.com/api/docs/guides/async-tool-calling
    yield* simple(
      "async/delayed-" + tag,
      cap,
      input(
        [
          user(),
          call.full,
          message.full,
          user(follow),
          answer("msg_other", "The return trip is at 18:10."),
          output,
        ],
        { tools, ...stateless },
      ),
    );
    const remembered = responses(
      ask({ tools, store: true }),
      [call, message],
      live(marker, signal("later.", "text", 1)),
      { id: "resp_long_job" },
    );
    const intervening = respond(
      input([user(follow)], {
        tools,
        previous_response_id: "resp_long_job",
        store: true,
      }),
      ["Return at", " 18:10."],
      { id: "resp_current", common: { previous_response_id: "resp_long_job" } },
      "msg_intervening",
    );
    const delivered = respond(
      input([output], {
        tools,
        store: true,
        previous_response_id: "resp_current",
      }),
      ["Result", " received."],
      { id: "resp_after", common: { previous_response_id: "resp_current" } },
      "msg_report",
    );
    // Sources checked 2026-12-18 · resp.tool.async
    // https://developers.openai.com/api/docs/guides/async-tool-calling
    yield* sequence("async/latest-" + tag, cap, [
      remembered,
      intervening,
      delivered,
    ]);
    const helper = isCustom ? free : timeTool;
    // Sources checked 2026-12-18 · resp.tool.async
    // https://developers.openai.com/api/docs/guides/async-tool-calling
    yield* invalid(
      "async/program-" + tag,
      cap,
      ask({
        tools: [
          { type: "programmatic_tool_calling" },
          { ...helper, async: true, allowed_callers: ["programmatic"] },
        ],
      }),
      "tools[1].async",
      "An asynchronous tool requires a direct call.",
    );
  }
  yield* asynchronousAfterBoth(cap, config);
  // Sources checked 2026-12-18 · resp.tool.async
  // https://developers.openai.com/api/docs/guides/async-tool-calling
  yield* invalid(
    "async/earlier",
    cap,
    ask({ tools }, "gpt-5.6-sol"),
    "tools[0].async",
    "Model does not support async tools.",
  );
}

function* asynchronousAfterBoth(
  cap: string,
  config: { async: boolean; allowed_callers: string[] },
): Plan {
  const wait = {
    type: "function",
    name: "wait_for",
    strict: true,
    parameters: {
      type: "object",
      properties: {
        handles: { type: "array", items: { type: "string" }, minItems: 1 },
      },
      required: ["handles"],
      additionalProperties: false,
    },
  };
  const task = {
    ...timeTool,
    ...config,
    parameters: {
      ...timeTool.parameters,
      properties: {
        ...timeTool.parameters.properties,
        task_handle: { type: "string" },
      },
      required: ["port", "task_handle"],
    },
  };
  const calls = ["a", "b"].map((id) => ({
    ...lookup(
      id,
      timeTool.name,
      '{"port":"north","task_handle":"job-' + id + '"}',
    ),
    async: true,
  }));
  // Sources checked 2026-12-18 · resp.tool.async
  // https://developers.openai.com/api/docs/guides/async-tool-calling
  yield* simple(
    "async/wait-after-both",
    cap,
    input(
      [
        user(),
        ...calls,
        lookup("wait", "wait_for", '{"handles":["job-a","job-b"]}'),
        result("b", '{"task_handle":"job-b","time":"09:35"}'),
        result("a", '{"task_handle":"job-a","time":"09:36"}'),
        result(
          "wait",
          '{"status":"completed","completed_task_handles":["job-b","job-a"]}',
        ),
      ],
      { tools: [task, wait], ...stateless },
    ),
  );
  // Sources checked 2026-12-18 · resp.tool.async
  // https://developers.openai.com/api/docs/guides/async-tool-calling
  yield* invalid(
    "async/hosted",
    cap,
    ask({ tools: [{ type: "web_search", async: true }] }),
    "tools[0].async",
    "Hosted tools do not support async.",
  );
}

function* toolChanges(): Plan {
  const cap = "resp.update.tools";
  const web = { type: "web_search" };
  const { local, mcp, root, previous, reference, definition, change, sets } =
    toolChangesLocalSetup(web);
  for (const [name, history] of Object.entries(sets)) {
    // Sources checked 2026-12-18 · resp.update.tools
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* simple(
      "update-tools/" + name,
      cap,
      input([...previous, ...history, user(follow)], root),
    );
  }
  const newCall = functionItem(
    "fc_available",
    "call_available",
    local.name,
    args,
  );
  // Sources checked 2026-12-18 · resp.update.tools
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample(
    "update-tools/new-call",
    cap,
    responses(
      input(
        [
          ...previous,
          change({ replace: [definition(local)] }),
          user("When do we arrive?"),
        ],
        root,
      ),
      [newCall],
      gate,
    ),
  );
  for (const [name, invalidTools] of Object.entries({
    mixed: { replace: [], add: [definition(local)] },
    removeWrapped: { remove: [reference(web)] },
    plainDefinition: { add: [local] },
    same: { add: [reference(web)], remove: [web] },
    changedLabel: {
      add: [
        definition({ ...mcp, server_url: "https://example.invalid/other" }),
      ],
    },
  }))
    // Sources checked 2026-12-18 · resp.update.tools
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* invalid(
      "update-tools/invalid-" + name,
      cap,
      input([...previous, change(invalidTools), user(follow)], root),
      "input[2].tools",
      "Invalid tool change.",
    );
}

function toolChangesLocalSetup(web: { type: string }) {
  const local = { ...timeTool, name: "arrival" };
  const mcp = {
    type: "mcp",
    server_label: "tides",
    server_url: "https://example.invalid/mcp",
    require_approval: "always",
  };
  const root = { tools: [timeTool, web, free, namespace, mcp], ...stateless };
  const previous = [user(), answer("msg_tools")];
  const reference = (reference: Obj) => ({ reference });
  const definition = (definition: Obj) => ({ definition });
  const change = (tools: Obj) => update({ tools });
  const mcpRef = { type: mcp.type, server_label: mcp.server_label };
  const nextServer = {
    ...mcp,
    server_label: "waves",
    server_url: "https://example.invalid/new",
  };
  const sets: Record<string, Obj[]> = {
    empty: [change({ replace: [] })],
    replace: [
      change({
        replace: [
          definition(local),
          reference(functionChoice),
          reference(customChoice),
        ],
      }),
    ],
    modify: [
      change({
        add: [definition({ ...timeTool, description: "Updated description." })],
      }),
    ],
    addAndRemove: [
      change({ add: [definition(local)], remove: [functionChoice, web] }),
    ],
    replacementServer: [
      change({ remove: [mcpRef], add: [definition(nextServer)] }),
    ],
    changeFormatAndTools: [
      update({
        text: { format: { type: "text" } },
        reasoning: { effort: "high" },
        tools: { replace: [reference(web), definition(local)] },
      }),
    ],
  };
  for (const [tag, ref] of Object.entries({
    function: functionChoice,
    custom: customChoice,
    web,
    mcp: mcpRef,
    method: { ...mcpRef, name: "high_water" },
    scope: { type: "namespace", name: namespace.name },
    member: { ...functionChoice, namespace: namespace.name },
    rawMember: { ...customChoice, namespace: namespace.name },
  })) {
    sets["restore-" + tag] = [
      change({ remove: [ref] }),
      user("Use other data."),
      answer("msg_changed"),
      change({ add: [reference(ref)] }),
    ];
  }
  return { local, mcp, root, previous, reference, definition, change, sets };
}

export function* localTools(): Plan {
  yield* functions();
  yield* custom();
  yield* choices();
  yield* asynchronous();
  yield* toolChanges();
}
