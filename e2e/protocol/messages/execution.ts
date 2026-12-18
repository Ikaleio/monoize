import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import {
  type Block,
  textBlock,
  toolBlock,
  wholeBlock,
} from "../fixtures/messages";
import {
  assistantTurn,
  beta,
  bill,
  body,
  call,
  cases,
  content,
  failure,
  next,
  phrase,
  plain,
  result,
  tool,
  toolGate,
  toolInput,
  toolResult,
  user,
  words,
} from "./common";
import { image } from "./media";
import { serverUse, webResult, webUsage } from "./server";

const container = {
  id: "container_01sandbox",
  expires_at: "2026-12-18T05:03:27.654Z",
  skills: null,
};
const meter = {
  code_execution_requests: 1,
  web_fetch_requests: 0,
  web_search_requests: 0,
};
const meta = {
  common: { container },
  delta: { container },
  usage: bill(542, 93, { server_tool_use: meter }),
  startUsage: bill(240, 1),
  deltaUsage: { input_tokens: 542, output_tokens: 93, server_tool_use: meter },
};
const codeCap = "msg.server.code";
const envCap = "msg.server.container";
const programCap = "msg.server.programmatic";
const remoteCap = "msg.server.mcp";
const execute = { type: "code_execution_20260521", name: "code_execution" };
const executeId = "srvtoolu_01calc";
const program = { code: "print(3 + 2)" };
const completed = {
  type: "code_execution_result",
  stdout: "5\n",
  stderr: "",
  return_code: 0,
  content: [],
};

function codeResult(name: string, id: string, result: Obj) {
  return wholeBlock({
    type: name + "_tool_result",
    tool_use_id: id,
    content: result,
  });
}

function* code(): Plan {
  const bash = "bash_code_execution";
  const editor = "text_editor_code_execution";
  const shell = { command: "printf 'North\\n'" };
  const bashResult = {
    type: "bash_code_execution_result",
    return_code: 0,
    stdout: "North\n",
    stderr: "",
    content: [{ type: "bash_code_execution_output", file_id: "file_01north" }],
  };
  const create = { command: "create", path: "times.txt", file_text: "North" };
  const createResult = {
    type: "text_editor_code_execution_create_result",
    is_file_update: false,
  };
  const replace = {
    command: "str_replace",
    path: "times.txt",
    old_str: "North",
    new_str: "South",
  };
  const replaceResult = {
    type: "text_editor_code_execution_str_replace_result",
    old_start: 1,
    old_lines: 1,
    new_start: 1,
    new_lines: 1,
    lines: ["-North", "+South"],
  };
  const view = { command: "view", path: "times.txt" };
  const viewResult = {
    type: "text_editor_code_execution_view_result",
    content: "South",
    file_type: "text",
    num_lines: 1,
    start_line: 1,
    total_lines: 1,
  };
  const chain: [string, Obj, Obj][] = [
    [editor, create, createResult],
    [editor, replace, replaceResult],
    [editor, view, viewResult],
    [bash, shell, bashResult],
  ];
  yield* codeReplay(chain);
  yield* codeScopes(bash, editor, shell, view);

  const skills = [
    { type: "anthropic", skill_id: "xlsx", version: "latest" },
    { type: "custom", skill_id: "skill_01ferry", version: "skver_01port" },
  ];
  const state = {
    ...container,
    skills: [{ ...skills[0], version: "20251013" }, skills[1]],
  };
  for (const first of [true, false]) {
    const request = body({
      tools: [execute],
      container: { ...(first ? {} : { id: container.id }), skills },
      messages: [
        {
          role: "user",
          content: [
            { type: "container_upload", file_id: "file_manifest" },
            { type: "text", text: "Read manifest." },
          ],
        },
      ],
    });
    // Sources checked 2026-12-18 · msg.server.container
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* cases(
      "code/skills-" + (first ? "create" : "reuse"),
      envCap,
      content(
        request,
        [
          serverUse(executeId, bash, { command: "printf manifest" }),
          codeResult(bash, executeId, {
            ...bashResult,
            stdout: "manifest",
            content: [
              { type: "bash_code_execution_output", file_id: "file_result" },
            ],
          }),
          textBlock(["Manifest", " read."]),
        ],
        live("Manifest", "read"),
        { common: { container: state }, delta: { container: state } },
      ),
      beta("files-api-2025-04-14,skills-2025-10-02"),
    );
  }
}

function* codeScopes(
  bash: string,
  editor: string,
  shell: { command: string },
  view: { command: string; path: string },
): Plan {
  const scopes = [
    [
      execute.name,
      program,
      [
        "invalid_tool_input",
        "unavailable",
        "too_many_requests",
        "execution_time_exceeded",
      ],
    ],
    [
      bash,
      shell,
      [
        "invalid_tool_input",
        "unavailable",
        "too_many_requests",
        "execution_time_exceeded",
        "output_file_too_large",
      ],
    ],
    [
      editor,
      view,
      [
        "invalid_tool_input",
        "unavailable",
        "too_many_requests",
        "execution_time_exceeded",
        "file_not_found",
      ],
    ],
  ] as const;
  for (const [name, input, errors] of scopes)
    for (const error_code of errors) {
      const error = {
        type: name + "_tool_result_error",
        error_code,
        ...(name === editor ? { error_message: "Missing file." } : {}),
      };
      // Sources checked 2026-12-18 · msg.server.code
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/code-execution-tool
      yield* cases(
        "code/" + name + "/" + error_code,
        codeCap,
        content(
          body({ tools: [execute] }),
          [
            serverUse(executeId, name, input),
            codeResult(name, executeId, error),
            textBlock(["This operation", " failed."]),
          ],
          live("operation", "failed"),
          meta,
        ),
      );
    }
  yield* codeNonzero(bash);
}

function* codeReplay(chain: [string, Obj, Obj][]): Plan {
  for (const type of [
    "code_execution_20250825",
    "code_execution_20260120",
    "code_execution_20260521",
  ]) {
    const blocks = chain.flatMap(([name, input, output], n) => {
      const id = "srvtoolu_step" + n;
      return [serverUse(id, name, input), codeResult(name, id, output)];
    });
    const request = body({ tools: [{ type, name: execute.name }] });
    // Sources checked 2026-12-18 · msg.server.code msg.server.container
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/code-execution-tool
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* cases(
      "code/" + type,
      codeCap + " " + envCap,
      content(
        request,
        [...blocks, textBlock(words)],
        live(signal("times.txt", "arguments"), "09:35"),
        meta,
      ),
    );
    // Sources checked 2026-12-18 · msg.server.code msg.server.container
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/code-execution-tool
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* cases(
      "code/replay-" + type,
      codeCap + " " + envCap,
      plain(
        {
          ...request,
          container: container.id,
          messages: [
            user,
            assistantTurn([
              ...blocks.map((b) => b.full),
              { type: "text", text: "File saved." },
            ]),
            next,
          ],
        },
        meta,
      ),
    );
  }
  yield* codeLegacyPython();
}

function* codeNonzero(bash: string): Plan {
  const executionFailed = {
    type: "bash_code_execution_result",
    return_code: 2,
    stdout: "",
    stderr: "Missing argument.\n",
    content: [],
  };
  // Sources checked 2026-12-18 · msg.server.code
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/code-execution-tool
  yield* cases(
    "code/nonzero",
    codeCap,
    content(
      body({ tools: [execute] }),
      [
        serverUse(executeId, bash, { command: "exit 2" }),
        codeResult(bash, executeId, executionFailed),
        textBlock(["Exit", " status 2."]),
      ],
      live("Exit", "status"),
      meta,
    ),
  );
}

function* codeLegacyPython(): Plan {
  const python = serverUse(executeId, execute.name, program);
  const output = {
    ...completed,
    content: [{ type: "code_execution_output", file_id: "file_chart" }],
  };
  // Sources checked 2026-12-18 · msg.server.code
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/code-execution-tool
  yield* cases(
    "code/legacy-python",
    codeCap,
    content(
      body({
        tools: [{ type: "code_execution_20250522", name: execute.name }],
      }),
      [
        python,
        codeResult(execute.name, executeId, output),
        textBlock(["Total", " is five."]),
      ],
      live("Total", "five"),
      meta,
    ),
    beta("code-execution-2025-05-22"),
    "Historical Python-only code execution profile.",
  );
}

function* programmatic(): Plan {
  const code = {
    code: 'import json\nprint(json.loads(await sail({"port":"north"}))["time"])',
  };
  const running = serverUse(executeId, execute.name, code);
  const caller = { type: "code_execution_20260120", tool_id: executeId };
  const requested = toolBlock(call.id, call.name, call.input, toolInput, {
    caller,
  });
  const complete = codeResult(execute.name, executeId, {
    ...completed,
    stdout: "09:35\n",
  });
  for (const declared of ["code_execution_20260120", "code_execution_20260521"])
    for (const allowed of [
      "code_execution_20260120",
      "code_execution_20260521",
    ]) {
      const tools = [
        { ...execute, type: declared },
        { ...tool, allowed_callers: [allowed] },
      ];
      const id = "code/program/" + declared + "-" + allowed;
      // Sources checked 2026-12-18 · msg.server.programmatic
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling
      yield* cases(
        id + "/waiting",
        programCap,
        content(
          body({ tools }),
          [running, requested],
          live(signal("sail", "arguments", 0), signal("north", "arguments", 1)),
          { ...meta, stop: "tool_use" },
        ),
      );
      for (const parts of [false, true]) {
        const value = parts
          ? { ...result, content: [{ type: "text", text: result.content }] }
          : result;
        const messages = [
          user,
          assistantTurn([running.full, requested.full]),
          toolResult([value]),
        ];
        // Sources checked 2026-12-18 · msg.server.programmatic msg.server.container
        // https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling
        // https://platform.claude.com/docs/en/api/beta/messages/create
        yield* cases(
          id + (parts ? "/blocks" : "/string"),
          programCap + " " + envCap,
          content(
            body({ tools, messages, container: container.id }),
            [complete, textBlock(words)],
            phrase,
            meta,
          ),
        );
      }
    }
  for (const [name, replies] of Object.entries({
    textAfter: [result, { type: "text", text: "New request." }],
    image: [{ ...result, content: [image] }],
    async: [{ ...result, status: "running" }],
  }))
    // Sources checked 2026-12-18 · msg.server.programmatic
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling
    yield* failure(
      "code/program/no-" + name,
      programCap,
      body({
        tools: [execute, { ...tool, allowed_callers: [execute.type] }],
        container: container.id,
        messages: [
          user,
          assistantTurn([running.full, requested.full]),
          toolResult(replies),
        ],
      }),
      "Provide only textual tool results to a running program.",
    );
  yield* programmaticProgramUnsupported(running, requested);
}

function* programmaticProgramUnsupported(
  running: Block,
  requested: Block,
): Plan {
  const indirect = { ...tool, allowed_callers: [execute.type] };
  const continuation = [
    user,
    assistantTurn([running.full, requested.full]),
    toolResult(),
  ];
  for (const [tag, extra] of Object.entries({
    noContainer: { messages: continuation },
    noRuntime: {
      messages: continuation,
      container: container.id,
      tools: [indirect],
    },
    strict: { tools: [execute, { ...indirect, strict: true }] },
    forced: { tool_choice: { type: "tool", name: tool.name } },
    single: { tool_choice: { type: "auto", disable_parallel_tool_use: true } },
  }))
    // Sources checked 2026-12-18 · msg.server.programmatic
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling
    yield* failure(
      "code/program/unsupported-" + tag,
      programCap,
      body({ tools: [execute, indirect], ...extra }),
      "Invalid programmatic call configuration.",
    );
  const timeout = codeResult(execute.name, executeId, {
    ...completed,
    stdout: "",
    stderr: "TimeoutError: tool response unavailable",
    return_code: 0,
  });
  // Sources checked 2026-12-18 · msg.server.programmatic
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling
  yield* cases(
    "code/program/late",
    programCap,
    content(
      body({
        tools: [execute, indirect],
        messages: continuation,
        container: container.id,
      }),
      [timeout, textBlock(["No result", " in time."])],
      live("result", "time"),
      meta,
    ),
  );
  const timeLimit = codeResult(execute.name, executeId, {
    ...completed,
    stdout: "",
    stderr: "detection_timeout",
    return_code: 1,
  });
  // Sources checked 2026-12-18 · msg.server.programmatic
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling
  yield* cases(
    "code/program/cell-timeout",
    programCap,
    content(
      body({ tools: [execute] }),
      [
        serverUse(executeId, execute.name, { code: "print('sample')" }),
        timeLimit,
        textBlock(["Cell", " timed out."]),
      ],
      live("Cell", "timed"),
      meta,
    ),
  );
  const hybrid = { ...tool, allowed_callers: ["direct", execute.type] };
  // Sources checked 2026-12-18 · msg.server.programmatic
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling
  yield* cases(
    "code/direct",
    programCap,
    content(
      body({ tools: [execute, hybrid] }),
      [
        toolBlock(call.id, call.name, call.input, toolInput, {
          caller: { type: "direct" },
        }),
      ],
      toolGate,
      { stop: "tool_use" },
    ),
  );
}

function* dynamic(): Plan {
  for (const search of [true, false])
    for (const response_inclusion of ["full", "excluded"]) {
      const name = search ? "web_search" : "web_fetch";
      const type = name + "_20260318";
      const id = "srvtoolu_web";
      const url = webResult.url;
      const request = body({
        tools: [
          {
            type,
            name,
            response_inclusion,
            allowed_callers: ["code_execution_20260120"],
          },
          execute,
        ],
        messages: [{ role: "user", content: "Check the departure at " + url }],
      });
      const input = search ? { query: "ferry" } : { url };
      const caller = { type: "code_execution_20260120", tool_id: executeId };
      const run = serverUse(executeId, execute.name, {
        code: "print(await " + name + "(" + JSON.stringify(input) + "))",
      });
      const fetched = {
        type: "web_fetch_result",
        url,
        retrieved_at: null,
        content: {
          type: "document",
          title: "Sailings",
          citations: null,
          source: { type: "text", media_type: "text/plain", data: "09:35" },
        },
      };
      const inner: Block[] =
        response_inclusion === "full"
          ? [
              serverUse(id, name, input, undefined, { caller }),
              wholeBlock({
                type: name + "_tool_result",
                tool_use_id: id,
                content: search ? [webResult] : fetched,
                caller,
              }),
            ]
          : [];
      const encoded = codeResult(execute.name, executeId, {
        type: "encrypted_code_execution_result",
        encrypted_stdout: "Y2lwaGVyLW91dC0x",
        stderr: "",
        return_code: 0,
        content: [],
      });
      // Sources checked 2026-12-18 · msg.server.code msg.server.search msg.server.fetch
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/code-execution-tool
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-search-tool
      // https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-fetch-tool
      yield* cases(
        "code/dynamic-" + name + "-" + response_inclusion,
        codeCap + (search ? " msg.server.search" : " msg.server.fetch"),
        content(request, [run, ...inner, encoded, textBlock(words)], phrase, {
          ...meta,
          ...webUsage(search ? 1 : 0, search ? 0 : 1),
        }),
      );
    }
  // Sources checked 2026-12-18 · msg.server.code
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/code-execution-tool
  yield* failure(
    "code/old-dynamic",
    codeCap,
    body({
      tools: [
        { type: "web_search_20260209", name: "web_search" },
        { ...execute, type: "code_execution_20250825" },
      ],
    }),
    "Dynamic filtering requires newer code execution.",
  );
}

export const mcpServer = {
  name: "harbor",
  type: "url",
  url: "https://harbor.invalid/mcp",
  authorization_token: "fixture-mcp-token-1",
};
export const mcpSet = { type: "mcp_toolset", mcp_server_name: mcpServer.name };
export const mcpUse = {
  type: "mcp_tool_use",
  id: "mcptoolu_01",
  server_name: mcpServer.name,
  name: "next",
  input: { port: "North" },
};
export const mcpResult = {
  type: "mcp_tool_result",
  tool_use_id: mcpUse.id,
  is_error: false,
  content: [{ type: "text", text: "09:35" }],
};
const listing = {
  type: "mcp_tool_listing",
  mcp_server_name: mcpServer.name,
  tools: [{ ...tool, name: "next" }],
};
const mcp = () =>
  toolBlock(mcpUse.id, mcpUse.name, mcpUse.input, ['{"port":"North"}'], {
    type: mcpUse.type,
    server_name: mcpUse.server_name,
  });

function* mcpCases(): Plan {
  const older = "mcp-client-2025-04-04";
  const latest = "mcp-client-2026-09-15";
  const stable = "mcp-client-2025-11-20";
  for (const version of [older, stable, latest])
    for (const failed of [true, false]) {
      const legacy = version === older;
      const server = legacy
        ? {
            ...mcpServer,
            tool_configuration: { allowed_tools: ["next"], enabled: true },
          }
        : mcpServer;
      const input = body({
        mcp_servers: [server],
        ...(legacy
          ? {}
          : {
              tools: [
                {
                  ...mcpSet,
                  default_config: { enabled: false },
                  configs: { next: { enabled: true, defer_loading: false } },
                },
              ],
            }),
      });
      const result = failed
        ? { ...mcpResult, is_error: true, content: "Port unavailable" }
        : mcpResult;
      const final = textBlock(failed ? ["No", " schedule."] : words);
      const blocks = [
        ...(version === latest ? [wholeBlock(listing)] : []),
        mcp(),
        wholeBlock(result),
        final,
      ];
      // Sources checked 2026-12-18 · msg.server.mcp
      // https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
      // https://platform.claude.com/docs/en/api/beta/messages/create
      yield* cases(
        "mcp/" + version + (failed ? "-error" : "-ok"),
        remoteCap,
        content(input, blocks, failed ? live("No", "schedule") : phrase),
        beta(version),
      );
    }
  yield* mcpCasesMcpPinned(latest, stable);
  // Sources checked 2026-12-18 · msg.server.mcp
  // https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* failure(
    "mcp/invalid-name",
    remoteCap,
    body({
      mcp_servers: [{ ...mcpServer, name: "has spaces" }],
      tools: [{ ...mcpSet, mcp_server_name: "has spaces" }],
    }),
    "Invalid MCP server name.",
    beta(stable),
    "mcp_server_name_invalid",
  );
}

function* mcpCasesMcpPinned(latest: string, stable: string): Plan {
  const pinned = { ...mcpSet, tools: listing.tools };
  const base = { tools: [mcpSet], mcp_servers: [mcpServer] };
  // Sources checked 2026-12-18 · msg.server.mcp
  // https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* cases(
    "mcp/pinned",
    remoteCap,
    content(
      body({ ...base, tools: [pinned] }),
      [mcp(), wholeBlock(mcpResult), textBlock(words)],
      phrase,
    ),
    beta(latest),
  );
  // Sources checked 2026-12-18 · msg.server.mcp
  // https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* cases(
    "mcp/listing-replay",
    remoteCap,
    plain(
      body({
        ...base,
        messages: [
          user,
          assistantTurn([
            listing,
            mcpUse,
            mcpResult,
            { type: "text", text: "09:35" },
          ]),
          next,
        ],
      }),
    ),
    beta(latest),
  );
  // Sources checked 2026-12-18 · msg.server.mcp
  // https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* cases(
    "mcp/tunnel",
    remoteCap,
    content(
      body({
        ...base,
        mcp_servers: [
          {
            ...mcpServer,
            url: "https://rail.workspace-tunnel.invalid/mcp",
          },
        ],
      }),
      [mcp(), wholeBlock(mcpResult), textBlock(words)],
      phrase,
    ),
    beta(stable),
    "The connector receives a tunnel hostname in the URL. The mock does not establish a real tunnel.",
  );
  const tools = [mcpSet, tool];
  const client = toolBlock(call.id, call.name, call.input, toolInput);
  // Sources checked 2026-12-18 · msg.server.mcp msg.server.pending
  // https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
  // https://platform.claude.com/docs/en/api/beta/messages/create
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
  yield* cases(
    "mcp/queued",
    remoteCap + " msg.server.pending",
    content(
      body({ ...base, tools }),
      [mcp(), client],
      live(signal("North", "arguments", 0), signal("north", "arguments", 1)),
      { stop: "tool_use" },
    ),
    beta(stable),
  );
  // Sources checked 2026-12-18 · msg.server.mcp msg.server.pending
  // https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
  // https://platform.claude.com/docs/en/api/beta/messages/create
  // https://platform.claude.com/docs/en/agents-and-tools/tool-use/server-tools
  yield* cases(
    "mcp/queued-result",
    remoteCap + " msg.server.pending",
    content(
      body({
        ...base,
        tools,
        messages: [user, assistantTurn([mcpUse, call]), toolResult()],
      }),
      [wholeBlock(mcpResult), textBlock(words)],
      phrase,
    ),
    beta(stable),
  );
  yield* mcpCasesMcpLimit(stable);
  for (const [label, tools] of Object.entries({
    duplicate: [mcpSet, mcpSet],
    missing: [],
    unknown: [{ ...mcpSet, mcp_server_name: "other" }],
  }))
    // Sources checked 2026-12-18 · msg.server.mcp
    // https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* failure(
      "mcp/" + label,
      remoteCap,
      body({ ...base, tools }),
      "Each MCP server needs a corresponding toolset.",
      beta(stable),
    );
}

function* mcpCasesMcpLimit(stable: string): Plan {
  for (const count of [20, 21]) {
    const servers = Array.from({ length: count }, (_, n) => ({
      type: "url",
      name: "rail" + n,
      url: "https://example.invalid/mcp/" + n,
    }));
    const input = body({
      mcp_servers: servers,
      tools: servers.map((x) => ({ ...mcpSet, mcp_server_name: x.name })),
    });
    if (count === 20)
      // Sources checked 2026-12-18 · msg.server.mcp
      // https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
      // https://platform.claude.com/docs/en/api/beta/messages/create
      yield* cases("mcp/limit", remoteCap, plain(input), beta(stable));
    else
      // Sources checked 2026-12-18 · msg.server.mcp
      // https://platform.claude.com/docs/en/agents-and-tools/mcp-connector
      // https://platform.claude.com/docs/en/api/beta/messages/create
      yield* failure(
        "mcp/over-limit",
        remoteCap,
        input,
        "At most twenty MCP servers.",
        beta(stable),
      );
  }
}

export function* execution(): Plan {
  yield* code();
  yield* programmatic();
  yield* dynamic();
  yield* mcpCases();
}
