import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import {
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
  exampleParts,
  input,
  invalid,
  lookup,
  proof,
  result,
  sample,
  sequence,
  simple,
  timeTool,
  user,
} from "./common";
import {
  patch,
  patchCall,
  patchOutput,
  shell,
  shellCall,
  shellOutput,
} from "./actions";
import { permission, proposal, remote } from "./mcp";
import { encrypted, stateless } from "./reasoning";

const cap = "resp.tool.program";
const programmatic = { type: "programmatic_tool_calling" };
const output_schema = {
  type: "object",
  properties: { minute: { type: "integer" } },
  required: ["minute"],
  additionalProperties: false,
};
const functionTool = {
  ...timeTool,
  output_schema,
  allowed_callers: ["programmatic"],
};
const returnTool = {
  ...functionTool,
  name: "return_time",
  allowed_callers: ["direct", "programmatic"],
};
const tools = [programmatic, functionTool, returnTool];
const parent = {
  type: "program",
  id: "prog_window",
  call_id: "call_window",
  code:
    'const [out,back] = await Promise.all([tools.departure({port:"north"}), tools.return_time({port:"east"})])\n' +
    "text(JSON.stringify({gap: back.minute - out.minute}))\n",
  fingerprint: "opaque+/v1:window==",
};
const caller = { type: "program", caller_id: parent.call_id };
const first = functionItem(
  "fc_A",
  "call_A",
  functionTool.name,
  ['{"port":"nor', 'th"}'],
  { caller },
);
const second = functionItem(
  "fc_B",
  "call_B",
  returnTool.name,
  ['{"port":"ea', 'st"}'],
  { caller },
);
const outputs = [
  { ...result("A", '{"minute":575}'), caller },
  { ...result("B", '{"minute":1090}'), caller },
];
const answered = {
  type: "program_output",
  id: "prog_out_window",
  call_id: parent.call_id,
  status: "completed",
  result: '{"gap":515}',
};
const prepared = [
  user("How many minutes between the two trips?"),
  encrypted,
  parent,
  first.full,
  second.full,
];
const gate = live(signal("nor", "arguments"), signal("th", "arguments"));
const arrive = outputMessage(["The gap", " is 515 minutes."], "msg_program", {
  phase: "final_answer",
});
const gap = live("The gap", "515");

function* nested(): Plan {
  const direct = responses(
    input([prepared[0]], { tools, tool_choice: programmatic, ...stateless }),
    [item(encrypted), item(parent), first, second],
    live(signal("nor", "arguments", 2), signal("ea", "arguments", 3)),
  );
  // Sources checked 2026-12-18 · resp.tool.program resp.tool.selection
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample("program/select", cap + " resp.tool.selection", direct);
  const body = input([...prepared, ...outputs], { tools, ...stateless });
  for (const [name, outcome, message, mark] of [
    ["completed", answered, arrive, gap],
    [
      "incomplete",
      { ...answered, status: "incomplete", result: "Stopped at one result." },
      outputMessage(["Only part", " of the result is available."]),
      live("Only part", "result"),
    ],
  ] as const)
    // Sources checked 2026-12-18 · resp.tool.program
    // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
    yield* sample(
      "program/" + name,
      cap,
      responses(body, [item(outcome), message], mark),
    );
  // Sources checked 2026-12-18 · resp.tool.program
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  yield* sample(
    "program/result-only",
    cap,
    responses(body, [item(answered)], { control: "terminal-only" }),
    responsesAPI,
    "A program result is one atomic item. The protocol defines no program result delta.",
  );
  // Sources checked 2026-12-18 · resp.tool.program
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  yield* sample(
    "program/reversed",
    cap,
    responses(
      input([...prepared, outputs[1], outputs[0]], { tools, ...stateless }),
      [item(answered), arrive],
      gap,
    ),
  );
  // Sources checked 2026-12-18 · resp.tool.program
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  yield* sample(
    "program/later-message",
    cap,
    responses(
      input([...prepared, ...outputs, answered], { tools, ...stateless }),
      [arrive],
      gap,
    ),
  );
  yield* nestedRespProgram();
}

function* nestedRespProgram(): Plan {
  const one = responses(
    input([prepared[0]], { store: true, tools }),
    [item(parent), first, second],
    gate,
    {
      id: "resp_program",
    },
  );
  const two = responses(
    input(outputs, {
      store: true,
      tools,
      previous_response_id: "resp_program",
    }),
    [item(answered)],
    { control: "terminal-only" },
    { id: "resp_report", common: { previous_response_id: "resp_program" } },
  );
  const three = responses(
    input([], { store: true, tools, previous_response_id: "resp_report" }),
    [arrive],
    gap,
    {
      id: "resp_answer",
      common: { previous_response_id: "resp_report" },
    },
  );
  // Sources checked 2026-12-18 · resp.tool.program
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  yield* sequence(
    "program/stored-parents",
    cap,
    [one, two, three],
    "The middle turn has one atomic program output and no text. Both other turns require a live delta.",
  );
  const invalidOutputs: Record<string, Obj> = {
    id: { ...outputs[0], call_id: parent.call_id },
    parent: { ...outputs[0], caller: { ...caller, caller_id: parent.id } },
    direct: { ...outputs[0], caller: { type: "direct" } },
    missing: result("A", '{"minute":575}'),
  };
  for (const [tag, value] of Object.entries(invalidOutputs)) {
    // Sources checked 2026-12-18 · resp.tool.program
    // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
    yield* invalid(
      "program/bad-child-" + tag,
      cap,
      input([...prepared, value, outputs[1]], { tools, ...stateless }),
      "input[5]",
      "The program output must refer to its original nested call.",
    );
  }
  for (const [tag, value] of Object.entries({
    failed: { ...answered, status: "failed" },
    object: { ...answered, result: { gap: 515 } },
    child: { ...answered, call_id: first.full.call_id },
  }))
    // Sources checked 2026-12-18 · resp.tool.program
    // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
    yield* invalid(
      "program/bad-result-" + tag,
      cap,
      input([...prepared, ...outputs, value], { tools, ...stateless }),
      "input[7]",
      "Invalid program output.",
    );
}

function* callerModes(): Plan {
  const extra = { allowed_callers: ["programmatic"] };
  const eligible: Record<string, Obj> = {
    custom: { type: "custom", name: "read_code" },
    mcp: {
      type: "mcp",
      server_label: "times",
      server_url: "https://example.invalid/mcp",
      require_approval: "always",
    },
    patch: { type: "apply_patch" },
    local: { type: "shell", environment: { type: "local" } },
    hosted: { type: "shell", environment: { type: "container_auto" } },
    interpreter: { type: "code_interpreter", container: { type: "auto" } },
  };
  for (const [name, tool] of Object.entries(eligible))
    // Sources checked 2026-12-18 · resp.tool.program
    // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
    yield* simple(
      "program/callers-" + name,
      cap,
      ask({ tools: [programmatic, { ...tool, ...extra }] }),
    );
  const raw = { ...eligible.custom, ...extra };
  const outer = {
    ...parent,
    code: 'text(await tools.read_code("pier 7"))',
    fingerprint: "opaque:raw/nested",
  };
  const nested = customItem(
    "ctc_nested",
    "call_raw",
    "read_code",
    ["pier", " 7"],
    { caller },
  );
  const customTools = [programmatic, raw];
  // Sources checked 2026-12-18 · resp.tool.program
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  yield* sample(
    "program/custom",
    cap,
    responses(
      ask({ tools: customTools }),
      [item(outer), nested],
      live(signal("pier", "arguments"), signal("7", "arguments")),
    ),
  );
  // Sources checked 2026-12-18 · resp.tool.program
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  yield* sample(
    "program/custom-return",
    cap,
    responses(
      input(
        [
          user(),
          outer,
          nested.full,
          {
            type: "custom_tool_call_output",
            call_id: "call_raw",
            caller,
            output: "09:35",
          },
        ],
        { tools: customTools },
      ),
      [item({ ...answered, result: "09:35" }), outputMessage(exampleParts)],
      proof,
    ),
  );
  for (const [tag, wrong] of Object.entries({
    noCallers: { ...functionTool, allowed_callers: [] },
    search: { type: "tool_search", allowed_callers: ["programmatic"] },
  }))
    // Sources checked 2026-12-18 · resp.tool.program
    // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
    yield* invalid(
      "program/callers-invalid-" + tag,
      cap,
      ask({ tools: [programmatic, wrong] }),
      "tools[1].allowed_callers",
      "Invalid programmatic caller configuration.",
    );
}

const search = "resp.tool.search";
const deferred = { ...timeTool, defer_loading: true };
const eager = { ...timeTool, name: "timezone", defer_loading: false };
const bundle = {
  type: "namespace",
  name: "routes",
  description: "Ferry information.",
  tools: [deferred, eager],
};
const scoped = functionItem(
  "fc_found",
  "call_found",
  timeTool.name,
  ['{"port":"nor', 'th"}'],
  {
    namespace: "routes",
  },
);
const hostedSearch = { type: "tool_search" };
const catalog = [bundle, hostedSearch];
const hosted = {
  type: "tool_search_call",
  id: "ts_lookup",
  execution: "server",
  arguments: { paths: ["routes"] },
  status: "completed",
  call_id: null,
};
const found = {
  type: "tool_search_output",
  id: "tso_lookup",
  execution: "server",
  status: "completed",
  call_id: null,
  tools: [{ ...bundle, tools: [deferred] }],
};
const clientSearch = {
  type: "tool_search",
  execution: "client",
  description: "Discover sample tools.",
  parameters: {
    type: "object",
    properties: { goal: { type: "string" } },
    required: ["goal"],
    additionalProperties: false,
  },
};
const requested = {
  type: "tool_search_call",
  id: "ts_user",
  execution: "client",
  status: "completed",
  call_id: "call_search",
  arguments: { goal: "Find departure times." },
};
const activation = {
  ...found,
  id: "tso_activated",
  execution: "client",
  call_id: requested.call_id,
};

function* discovery(): Plan {
  for (const tool of [hostedSearch, { ...hostedSearch, execution: "server" }]) {
    const body = ask({ tools: [bundle, tool], ...stateless });
    // Sources checked 2026-12-18 · resp.tool.search
    // https://developers.openai.com/api/docs/guides/tools-tool-search
    yield* sample(
      "search/" + ("execution" in tool ? "explicit" : "default"),
      search,
      responses(
        body,
        [
          item(hosted, { ...hosted, status: "in_progress" }),
          item(found),
          scoped,
        ],
        gate,
      ),
    );
  }
  // Sources checked 2026-12-18 · resp.tool.search
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  yield* simple(
    "search/hosted-replay",
    search,
    input(
      [
        user(),
        encrypted,
        hosted,
        found,
        scoped.full,
        result("found"),
        answer("msg_first"),
        user("Repeat the lookup."),
      ],
      { tools: catalog, ...stateless },
    ),
  );
  const lookupOnly = responses(
    ask({ tools: [clientSearch], ...stateless }),
    [item(requested)],
    {
      control: "terminal-only",
    },
  );
  // Sources checked 2026-12-18 · resp.tool.search
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  yield* sample(
    "search/client-atomic",
    search,
    lookupOnly,
    responsesAPI,
    "Tool search emits one typed arguments object. It has no argument fragments.",
  );
  const phase = outputMessage(
    ["Looking for", " the right tool."],
    "msg_searching",
    { phase: "commentary" },
  );
  const issued = responses(
    ask({ tools: [clientSearch], store: true }),
    [phase, item(requested)],
    live("Looking", "tool."),
    { id: "resp_lookup" },
  );
  const loaded = responses(
    input([activation], {
      tools: [clientSearch],
      store: true,
      previous_response_id: "resp_lookup",
    }),
    [scoped],
    gate,
    { id: "resp_found", common: { previous_response_id: "resp_lookup" } },
  );
  // Sources checked 2026-12-18 · resp.tool.search
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  yield* sequence("search/on-demand", search, [issued, loaded]);
  // Sources checked 2026-12-18 · resp.tool.search
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  yield* sample(
    "search/client-replay",
    search,
    responses(
      input([user(), phase.full, requested, activation], {
        tools: [clientSearch],
        ...stateless,
      }),
      [scoped],
      gate,
    ),
  );
  // Sources checked 2026-12-18 · resp.tool.search
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  yield* simple(
    "search/no-result",
    search,
    input([user(), requested, { ...activation, tools: [] }], {
      tools: [clientSearch],
    }),
  );
  yield* discoverySearchAdditional();
}

function* discoverySearchAdditional(): Plan {
  const later = {
    type: "additional_tools",
    id: "at_1",
    role: "developer",
    tools: [bundle],
  };
  const remapped = {
    ...later,
    id: "at_2",
    tools: [
      {
        ...bundle,
        tools: [
          { ...deferred, description: "Revised departure description." },
          eager,
        ],
      },
    ],
  };
  // Sources checked 2026-12-18 · resp.tool.search
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  yield* sample(
    "search/additional",
    search,
    responses(
      input(
        [user(), answer("msg_intro"), later, user("Use these."), hosted, found],
        {
          tools: [hostedSearch],
          ...stateless,
        },
      ),
      [scoped],
      gate,
    ),
  );
  // Sources checked 2026-12-18 · resp.tool.search
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  yield* simple(
    "search/replacement",
    search,
    input(
      [
        user(),
        later,
        { ...lookup("time", "timezone"), namespace: bundle.name },
        result("time", "UTC+8"),
        answer("msg_intro"),
        remapped,
        user("Ask again."),
      ],
      { tools: [hostedSearch] },
    ),
  );
  const grouped = {
    ...hosted,
    arguments: { paths: ["departure", "return_time"] },
  };
  const subset = [
    { ...functionTool, defer_loading: true },
    { ...returnTool, defer_loading: true },
  ];
  // Sources checked 2026-12-18 · resp.tool.search resp.tool.program
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  yield* sample(
    "search/before-program",
    search + " " + cap,
    responses(
      ask({ tools: [programmatic, hostedSearch, ...subset] }),
      [
        item(grouped),
        item({ ...found, tools: subset }),
        item(parent),
        first,
        second,
      ],
      gate,
    ),
  );
  for (const [tag, controls] of Object.entries({
    scope: { tools: [hostedSearch, { ...bundle, defer_loading: true }] },
    required: { tools: [clientSearch], tool_choice: "required" },
  }))
    // Sources checked 2026-12-18 · resp.tool.search
    // https://developers.openai.com/api/docs/guides/tools-tool-search
    yield* invalid(
      "search/invalid-" + tag,
      search,
      ask(controls),
      "tools",
      "Invalid search configuration.",
    );
  // Sources checked 2026-12-18 · resp.tool.search
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  yield* invalid(
    "search/unmatched-result",
    search,
    input([user(), requested, { ...activation, call_id: "call_wrong" }], {
      tools: [clientSearch],
    }),
    "input[2].call_id",
    "Mismatched client search result.",
  );
  // Sources checked 2026-12-18 · resp.tool.search
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  yield* sample(
    "search/initial-model",
    search,
    respond(ask({ tools: catalog }, "gpt-5.4")),
  );
}

export function* programCases(): Plan {
  yield* nested();
  yield* callerModes();
  yield* programPauses();
  yield* discovery();
}

function* programPauses(): Plan {
  const program = {
    ...parent,
    id: "prog_repeat",
    fingerprint: "opaque-sequential",
    code:
      'const first = await tools.departure({port:"north"})\n' +
      'const second = await tools.departure({port:"east"})\ntext(JSON.stringify([first.minute, second.minute]))',
  };
  const child = functionItem(
    "fc_B",
    "call_B",
    functionTool.name,
    ['{"port":"ea', 'st"}'],
    { caller },
  );
  const start = responses(
    ask({ tools, store: true }),
    [item(program), first],
    gate,
    { id: "resp_program_1" },
  );
  const resume = responses(
    input([outputs[0]], {
      tools,
      store: true,
      previous_response_id: "resp_program_1",
    }),
    [child],
    live(signal("ea", "arguments"), signal("st", "arguments")),
    {
      id: "resp_program_2",
      common: { previous_response_id: "resp_program_1" },
    },
  );
  const final = responses(
    input([outputs[1]], {
      tools,
      store: true,
      previous_response_id: "resp_program_2",
    }),
    [item({ ...answered, result: "[575,1090]" }), arrive],
    gap,
    {
      id: "resp_program_3",
      common: { previous_response_id: "resp_program_2" },
    },
  );
  // Sources checked 2026-12-18 · resp.tool.program
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  yield* sequence("program/two-pauses", cap, [start, resume, final]);
  const short = outputMessage(["One interval", " begins"], "msg_interrupt", {
    status: "incomplete",
  });
  // Sources checked 2026-12-18 · resp.tool.program
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  yield* sample(
    "program/outer-incomplete",
    cap,
    responses(
      input([...prepared, ...outputs], {
        ...stateless,
        tools,
        max_output_tokens: 16,
      }),
      [item(answered), short],
      live("interval", "begins"),
      {
        status: "incomplete",
        incomplete: "max_output_tokens",
        usage: {
          input_tokens: 500,
          input_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
          output_tokens: 16,
          output_tokens_details: { reasoning_tokens: 0 },
          total_tokens: 516,
        },
      },
    ),
  );
  yield* programPausesProgramRequest();
}

function* programPausesProgramRequest(): Plan {
  const note = outputMessage(
    ["Preparing", " the local example."],
    "msg_client_handoff",
    { phase: "commentary" },
  );
  for (const [tag, tool, emitted, output, code] of [
    [
      "patch",
      patch,
      patchCall,
      patchOutput,
      'text(await tools.apply_patch({operation:{type:"update_file",path:"sample/board.txt",diff:"@@\\n day\\n-09:00\\n+09:35\\n"}}))',
    ],
    [
      "shell",
      shell,
      shellCall,
      shellOutput,
      'text(await tools.shell({commands:["printf \\"north\\\\n\\"","printf \\"late\\\\n\\" >&2"]}))',
    ],
  ] as const) {
    const program = { ...parent, fingerprint: "state-" + tag, code };
    const tools = [
      programmatic,
      { ...tool, allowed_callers: ["programmatic"] },
    ];
    const nested = { ...emitted, caller };
    const result = { ...output, caller };
    // Sources checked 2026-12-18 · resp.tool.program
    // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
    yield* sample(
      "program/request-" + tag,
      cap,
      responses(
        ask({ tools }),
        [note, item(program), item(nested)],
        live("Preparing", "local"),
      ),
    );
    // Sources checked 2026-12-18 · resp.tool.program
    // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
    yield* sample(
      "program/replay-" + tag,
      cap,
      responses(
        input([user(), note.full, program, nested, result], {
          tools,
          ...stateless,
        }),
        [
          item({ ...answered, result: "Example complete." }),
          outputMessage(["The example", " completed."]),
        ],
        live("example", "completed"),
      ),
    );
  }
  const mcp = { ...remote, allowed_callers: ["programmatic"] };
  const queued = {
    ...parent,
    fingerprint: "state-mcp",
    code: 'text(await tools.get_board({port:"north"}))',
  };
  const firstTurn = responses(
    ask({ store: true, tools: [programmatic, mcp] }),
    [note, item(queued), item(proposal)],
    live("Preparing", "local"),
    { id: "resp_program_review" },
  );
  const call = {
    type: "mcp_call",
    id: "mcp_program",
    name: proposal.name,
    server_label: proposal.server_label,
    arguments: proposal.arguments,
    output: "09:35",
    status: "completed",
    approval_request_id: proposal.id,
    error: null,
  };
  const complete = responses(
    input([permission], {
      tools: [programmatic, mcp],
      previous_response_id: "resp_program_review",
    }),
    [
      item(call),
      item({ ...answered, result: "09:35" }),
      outputMessage(exampleParts),
    ],
    proof,
    {
      id: "resp_program_mcp",
      common: { previous_response_id: "resp_program_review" },
    },
  );
  // Sources checked 2026-12-18 · resp.tool.program resp.tool.approval
  // https://developers.openai.com/api/docs/guides/tools-programmatic-tool-calling
  // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
  yield* sequence("program/approval", cap + " resp.tool.approval", [
    firstTurn,
    complete,
  ]);
}
