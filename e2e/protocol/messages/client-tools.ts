import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import { toolBlock } from "../fixtures/messages";
import {
  assistantTurn,
  beta,
  body,
  call,
  cases,
  content,
  current,
  failure,
  lastOpus,
  legacy,
  next,
  opus,
  plain,
  priorAnswer,
  result,
  sonnet,
  tool,
  toolGate,
  toolHistory,
  toolInput,
  toolResult,
  user,
} from "./common";
import { document, image } from "./media";

const declaration = "msg.tool.declaration";
const calls = "msg.tool.call";
const change = "msg.tool.changes";
const catalog = "msg.tool.catalog";
const cache_control = { type: "ephemeral" };
const rich = {
  ...tool,
  type: "custom",
  allowed_callers: ["direct"],
  strict: true,
  input_examples: [{ port: "north" }],
};
const deferred = { ...tool, name: "next_sailing", defer_loading: true };

function* custom(): Plan {
  for (const [name, tool_choice] of Object.entries({
    none: { type: "none" },
    auto: { type: "auto" },
    single: { type: "auto", disable_parallel_tool_use: true },
    any: { type: "any", disable_parallel_tool_use: false },
    named: { type: "tool", name: tool.name, disable_parallel_tool_use: true },
  })) {
    const input = body({ tools: [rich, deferred], tool_choice });
    const wire =
      name === "none"
        ? plain(input)
        : content(
            input,
            [
              toolBlock(call.id, call.name, call.input, toolInput, {
                caller: { type: "direct" },
              }),
            ],
            toolGate,
            { stop: "tool_use" },
          );
    // Sources checked 2026-12-18 · msg.tool.declaration msg.stops
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
    // https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons
    yield* cases("tools/selection-" + name, declaration + " msg.stops", wire);
  }
  const old = beta("fine-grained-tool-streaming-2025-05-14");
  for (const flag of [false, true, undefined, null]) {
    const eager = flag === undefined ? {} : { eager_input_streaming: flag };
    const input = body({ tools: [{ ...tool, ...eager }] });
    const target = flag === true ? current : old;
    const wire = content(
      input,
      [toolBlock(call.id, call.name, call.input, toolInput)],
      toolGate,
      {
        stop: "tool_use",
      },
    );
    // Sources checked 2026-12-18 · msg.tool.declaration
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
    yield* cases("tools/eager-" + String(flag), declaration, wire, target);
  }
  for (const [tag, tools] of Object.entries({
    duplicate: [tool, tool],
    allDeferred: [deferred],
    cachedDeferred: [tool, { ...deferred, cache_control }],
    strictProgram: [
      { ...rich, allowed_callers: ["code_execution_20260120"] },
      { type: "code_execution_20260120", name: "code_execution" },
    ],
    badExample: [{ ...rich, input_examples: [{ port: 2 }] }],
    unknownChoice: [tool],
  }))
    // Sources checked 2026-12-18 · msg.tool.declaration
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
    yield* failure(
      "tools/declaration-" + tag,
      declaration,
      body({
        tools,
        ...(tag === "unknownChoice"
          ? { tool_choice: { type: "tool", name: "unlisted" } }
          : {}),
      }),
      "Invalid tool declaration.",
      current,
      tag === "duplicate" ? "tool_name_conflict" : undefined,
    );
  yield* customTooluSouth();
}

function* customTooluSouth(): Plan {
  const second = { ...call, id: "toolu_02south", input: { port: "south" } };
  const first = toolBlock(call.id, call.name, call.input, toolInput);
  const other = toolBlock(second.id, second.name, second.input, [
    '{"port":"sou',
    'th"}',
  ]);
  // Sources checked 2026-12-18 · msg.tool.declaration msg.tool.call
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
  // https://platform.claude.com/docs/en/api/messages/create
  yield* cases(
    "tools/parallel",
    declaration + " " + calls,
    content(
      body({ tools: [tool] }),
      [first, other],
      live(signal("north", "arguments", 0), signal("south", "arguments", 1)),
      { stop: "tool_use" },
    ),
  );
  const pair = assistantTurn([call, second]);
  const otherResult = {
    type: "tool_result",
    tool_use_id: second.id,
    content: "Not found.",
    is_error: true,
  };
  // Sources checked 2026-12-18 · msg.tool.call
  // https://platform.claude.com/docs/en/api/messages/create
  yield* cases(
    "tools/return-both",
    calls,
    plain(
      body({
        tools: [tool],
        messages: [
          user,
          pair,
          toolResult([
            otherResult,
            result,
            { type: "text", text: "Compare both results." },
          ]),
        ],
      }),
    ),
  );
  const search = {
    type: "search_result",
    title: "Station",
    source: "https://example.invalid/harbor",
    content: [{ type: "text", text: "North pier" }],
    citations: { enabled: true },
  };
  for (const [name, value] of Object.entries({
    blank: "",
    string: "Found.",
    parts: [
      { type: "text", text: "North" },
      { type: "text", text: " pier" },
    ],
    image: [{ type: "text", text: "Map" }, image],
    file: [document],
    search: [search],
    reference: [{ type: "tool_reference", tool_name: deferred.name }],
  })) {
    const messages = [
      user,
      assistantTurn([call]),
      toolResult([{ ...result, content: value }]),
    ];
    // Sources checked 2026-12-18 · msg.tool.call
    // https://platform.claude.com/docs/en/api/messages/create
    yield* cases(
      "tools/return-" + name,
      calls,
      plain(body({ tools: [tool, deferred], messages })),
    );
  }
  for (const [tag, after] of Object.entries({
    unknown: [
      toolResult([{ ...result, tool_use_id: "toolu_unknown" }, otherResult]),
    ],
    missing: [toolResult([result])],
    repeated: [toolResult([result, result, otherResult])],
    textFirst: [
      toolResult([{ type: "text", text: "Too early" }, result, otherResult]),
    ],
    delayed: [next, toolResult([result, otherResult])],
  }))
    // Sources checked 2026-12-18 · msg.tool.call
    // https://platform.claude.com/docs/en/api/messages/create
    yield* failure(
      "tools/reject-" + tag,
      calls,
      body({ tools: [tool], messages: [user, pair, ...after] }),
      "Send one matching result per call before user text.",
    );
}

function* changes(): Plan {
  const inline = "inline-tools-2026-09-15";
  const dated = "mid-conversation-tool-changes-2026-07-01";
  const ref = (name: string) => ({ type: "tool_reference", name });
  const add = (tool: Obj) => ({ type: "tool_addition", tool });
  const remove = (tool: Obj) => ({ type: "tool_removal", tool });
  const define = (definition: Obj) => ({ type: "tool_definition", definition });
  const system = (...content: Obj[]) => ({ role: "system", content });
  const base = (parts: Obj[], options: Obj = {}) =>
    body(
      {
        tools: [tool, deferred],
        messages: [user, priorAnswer, next, system(...parts)],
        ...options,
      },
      lastOpus,
    );
  for (const header of [inline, dated]) {
    const input = base([
      remove(ref(tool.name)),
      { type: "text", text: "Use the new table." },
      add(ref(deferred.name)),
    ]);
    // Sources checked 2026-12-18 · msg.tool.changes
    // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
    yield* cases(
      "tools/replace-" + header,
      change,
      content(
        input,
        [toolBlock("toolu_new", deferred.name, { port: "north" }, toolInput)],
        toolGate,
        {
          stop: "tool_use",
        },
      ),
      beta(header),
    );
  }
  const added = add(define({ ...tool, name: "arrival" }));
  const replaced = add(define({ ...tool, description: "New schedule." }));
  // Sources checked 2026-12-18 · msg.tool.changes
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* cases(
    "tools/inline-only",
    change,
    plain(base([added], { tools: [deferred] })),
    beta(inline),
  );
  // Sources checked 2026-12-18 · msg.tool.changes
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* cases(
    "tools/redefine",
    change,
    plain(base([remove(ref(tool.name)), replaced])),
    beta(inline),
  );
  // Sources checked 2026-12-18 · msg.tool.changes
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* failure(
    "tools/no-inline",
    change,
    base([added]),
    "An inline definition requires the current beta.",
    beta(dated),
  );
  // Sources checked 2026-12-18 · msg.tool.changes
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* failure(
    "tools/unbound",
    change,
    base([add(ref("unknown"))]),
    "The named tool was not declared.",
    beta(inline),
    "tool_reference_unresolved",
  );
  yield* changesSameType(inline, add, define, base, replaced);
  const remote = "harbor";
  const refSet = { type: "mcp_toolset_reference", server_name: remote };
  const refOne = {
    type: "mcp_tool_reference",
    name: "tides",
    server_name: remote,
  };
  const mcp = {
    tools: [tool, { type: "mcp_toolset", mcp_server_name: remote }],
    mcp_servers: [
      { type: "url", name: remote, url: "https://example.invalid/mcp" },
    ],
  };
  for (const [tag, which] of Object.entries({ member: refOne, set: refSet })) {
    const values = [
      user,
      system(remove(which)),
      priorAnswer,
      next,
      system(add(which)),
    ];
    // Sources checked 2026-12-18 · msg.tool.changes
    // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
    yield* cases(
      "tools/mcp-change-" + tag,
      change,
      plain(base([], { ...mcp, messages: values })),
      beta(inline + ",mcp-client-2025-11-20"),
    );
  }
}

function* changesSameType(
  inline: string,
  add: (tool: Obj) => { type: string; tool: Obj },
  define: (definition: Obj) => { type: string; definition: Obj },
  base: (parts: Obj[], options?: Obj) => Obj,
  replaced: { type: string; tool: Obj },
): Plan {
  // Sources checked 2026-12-18 · msg.tool.changes
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* cases(
    "tools/redefine-same-type",
    change,
    plain(base([replaced])),
    beta(inline),
  );
  // Sources checked 2026-12-18 · msg.tool.changes
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* cases(
    "tools/redeclare",
    change,
    plain(base([add(define(tool))])),
    beta(inline),
  );
  // Sources checked 2026-12-18 · msg.tool.changes
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* failure(
    "tools/cross-type",
    change,
    base([add(define({ type: "bash_20250124", name: "bash" }))], {
      tools: [{ ...tool, name: "bash" }],
    }),
    "Name belongs to another tool type.",
    beta(inline),
    "tool_name_conflict",
  );
}

function* fixedTools(): Plan {
  const label =
    "Historical type retained in the Anthropic beta schema. This does not assert current model availability.";
  const choices: [Obj, Obj, string, string?][] = [];
  for (const version of ["20241022", "20250124"]) {
    choices.push([
      { type: "bash_" + version, name: "bash", cache_control },
      { command: "printf example" },
      version === "20241022" ? "claude-3-5-sonnet-20241022" : sonnet,
      "computer-use-" + (version === "20241022" ? "2024-10-22" : "2025-01-24"),
    ]);
  }
  for (const version of ["20241022", "20250124", "20250429", "20250728"]) {
    const old = version < "20250429";
    choices.push([
      {
        type: "text_editor_" + version,
        name: old ? "str_replace_editor" : "str_replace_based_edit_tool",
        ...(version === "20250728" ? { max_characters: 8000 } : {}),
      },
      { command: "view", path: "/workspace/notes.txt", view_range: [1, 4] },
      old
        ? version === "20241022"
          ? "claude-3-5-sonnet-20241022"
          : "claude-3-7-sonnet-20250219"
        : sonnet,
      old
        ? "computer-use-" +
          (version === "20241022" ? "2024-10-22" : "2025-01-24")
        : undefined,
    ]);
  }
  for (const [version, header, model] of [
    ["20241022", "2024-10-22", "claude-3-5-sonnet-20241022"],
    ["20250124", "2025-01-24", "claude-haiku-4-5-20251001"],
    ["20251124", "2025-11-24", sonnet],
  ])
    choices.push([
      {
        type: "computer_" + version,
        name: "computer",
        display_width_px: 1280,
        display_height_px: 800,
        display_number: 2,
        ...(version === "20251124" ? { enable_zoom: true } : {}),
      },
      version === "20251124"
        ? { action: "zoom", region: [12, 22, 176, 200] }
        : { action: "mouse_move", coordinate: [86, 47] },
      model,
      "computer-use-" + header,
    ]);
  for (const [descriptor, input, model, header] of choices) {
    const api = header
      ? { ...legacy, headers: { ...legacy.headers, "anthropic-beta": header } }
      : current;
    const history = [
      user,
      assistantTurn([
        { type: "tool_use", name: descriptor.name, input, id: "toolu_proto" },
      ]),
      toolResult([
        {
          type: "tool_result",
          content: descriptor.name === "computer" ? [image] : "Recorded.",
          tool_use_id: "toolu_proto",
        },
      ]),
    ];
    // Sources checked 2026-12-18 · msg.tool.catalog
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* cases(
      "tools/catalog-" + descriptor.type,
      catalog,
      plain(body({ tools: [descriptor], messages: history }, model)),
      api,
      model.startsWith("claude-3") ? label : undefined,
    );
  }
  const path = "/memories/timetable.md";
  const commands = [
    { command: "view", path, view_range: [1, 20] },
    { command: "create", path, file_text: "Platform 4" },
    { command: "str_replace", path, old_str: "4", new_str: "7" },
    { command: "insert", path, insert_line: 1, insert_text: "Next service" },
    { command: "delete", path },
    { command: "rename", old_path: path, new_path: "/memories/updated.md" },
  ];
  for (const input of commands) {
    const request = body({
      tools: [{ type: "memory_20250818", name: "memory" }],
      messages: [
        user,
        assistantTurn([
          { type: "tool_use", id: "toolu_mem", name: "memory", input },
        ]),
        toolResult([
          { type: "tool_result", tool_use_id: "toolu_mem", content: "Done." },
        ]),
      ],
    });
    // Sources checked 2026-12-18 · msg.tool.catalog
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-reference
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* cases("tools/memory-" + input.command, catalog, plain(request));
  }
}

function* asynchronous(): Plan {
  const cap = "msg.tool.async";
  const wait = { type: "wait_20261101", name: "wait", max_wait_seconds: 60 };
  const waiting = {
    type: "tool_use",
    id: "toolu_wait",
    name: "wait",
    input: { timeout_seconds: 12 },
  };
  const running = {
    ...result,
    status: "running",
    content: "Job A is still running.",
  };
  const woken = {
    type: "tool_result",
    tool_use_id: waiting.id,
    content: "A result arrived.",
  };
  const history = [user, assistantTurn([call]), toolResult([running])];
  const base = (messages: Obj[], tools: Obj[] = [tool, wait]) =>
    body({ tools, messages }, opus);
  const callWait = toolBlock(waiting.id, waiting.name, waiting.input, [
    '{"timeout_seconds":',
    "12}",
  ]);
  for (const value of [undefined, 1, 86400]) {
    const descriptor =
      value === undefined
        ? { type: wait.type, name: wait.name }
        : { ...wait, max_wait_seconds: value };
    // Sources checked 2026-12-18 · msg.tool.async
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/async-tools
    yield* cases(
      "async/open-" + String(value),
      cap,
      content(
        base(history, [tool, descriptor]),
        [callWait],
        live(signal("timeout", "arguments"), signal("12", "arguments")),
        { stop: "tool_use" },
      ),
    );
  }
  for (const value of [0, 86401])
    // Sources checked 2026-12-18 · msg.tool.async
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/async-tools
    yield* failure(
      "async/limit-" + value,
      cap,
      base([user], [tool, { ...wait, max_wait_seconds: value }]),
      "Wait duration out of range.",
    );
  for (const status of ["completed", "failed", "implicit"]) {
    const late = {
      ...result,
      ...(status !== "implicit" ? { status } : {}),
      content: status === "failed" ? "No service." : "09:35",
    };
    const events = [
      ...history,
      assistantTurn([waiting]),
      toolResult([woken, late, { type: "text", text: "Continue." }]),
    ];
    // Sources checked 2026-12-18 · msg.tool.async
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/async-tools
    yield* cases("async/late-" + status, cap, plain(base(events)));
    if (status !== "implicit")
      // Sources checked 2026-12-18 · msg.tool.async
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/async-tools
      yield* cases(
        "async/immediate-" + status,
        cap,
        plain(base([user, assistantTurn([call]), toolResult([late])], [tool])),
      );
  }
  yield* asynchronousTooluWait2(cap, waiting, running, woken, history, base);
}

function* asynchronousTooluWait2(
  cap: string,
  waiting: {
    type: string;
    id: string;
    name: string;
    input: { timeout_seconds: number };
  },
  running: {
    status: string;
    content: string;
    type: string;
    tool_use_id: string;
  },
  woken: { type: string; tool_use_id: string; content: string },
  history: (
    { role: string; content: string } | { role: string; content: Obj[] }
  )[],
  base: (messages: Obj[], tools?: Obj[]) => Obj,
): Plan {
  const call2 = { ...waiting, id: "toolu_wait2", input: {} };
  // Sources checked 2026-12-18 · msg.tool.async
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/async-tools
  yield* cases(
    "async/updates",
    cap,
    plain(
      base([
        ...history,
        assistantTurn([waiting]),
        toolResult([woken, running]),
        assistantTurn([call2]),
        toolResult([
          { ...woken, tool_use_id: call2.id },
          { ...result, status: "completed" },
        ]),
      ]),
    ),
  );
  const wrong: Record<string, Obj[]> = {
    conflict: [
      user,
      assistantTurn([call]),
      toolResult([{ ...running, is_error: false }]),
    ],
    blank: [
      user,
      assistantTurn([call]),
      toolResult([{ ...result, status: "failed", content: "" }]),
    ],
    binaryFailure: [
      user,
      assistantTurn([call]),
      toolResult([{ ...result, status: "failed", content: [image] }]),
    ],
    closed: [
      ...toolHistory,
      assistantTurn([waiting]),
      toolResult([woken, result]),
    ],
    wait: [
      ...history,
      assistantTurn([waiting]),
      toolResult([{ ...woken, status: "running" }]),
    ],
  };
  for (const [tag, messages] of Object.entries(wrong))
    // Sources checked 2026-12-18 · msg.tool.async
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/async-tools
    yield* failure(
      "async/reject-" + tag,
      cap,
      base(messages),
      "Invalid async result sequence.",
    );
  // Sources checked 2026-12-18 · msg.tool.async
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/async-tools
  yield* failure(
    "async/no-wait",
    cap,
    base(history, [tool]),
    "Running calls require the wait tool.",
  );
  const remove = {
    role: "system",
    content: [
      {
        type: "tool_removal",
        tool: { type: "tool_reference", name: tool.name },
      },
    ],
  };
  // Sources checked 2026-12-18 · msg.tool.async
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/async-tools
  yield* cases(
    "async/withdrawn",
    cap,
    plain(
      base([
        ...history,
        remove,
        assistantTurn([waiting]),
        toolResult([woken, { ...result, status: "completed" }]),
      ]),
    ),
    beta("inline-tools-2026-09-15"),
  );
}

export function* clientTools(): Plan {
  yield* custom();
  yield* changes();
  yield* fixedTools();
  yield* asynchronous();
}
