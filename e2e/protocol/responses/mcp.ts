import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import {
  item,
  outputMessage,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import {
  ask,
  exampleParts,
  incremental,
  input,
  invalid,
  proof,
  sample,
  sequence,
  simple,
  timeTool,
  user,
} from "./common";
import { stateless } from "./reasoning";

const cap = "resp.tool.mcp";
const approval = "resp.tool.approval";
const server_label = "ferries";
const name = "get_board";
const header = {
  type: "mcp",
  server_label,
  server_description: "Read sample timetables.",
};
export const remote = {
  ...header,
  server_url: "https://mcp.example.invalid/v1/",
  require_approval: "always",
};
const args = '{"port":"north"}';
const method = {
  name,
  input_schema: timeTool.parameters,
  description: "Return the board.",
  annotations: { readOnlyHint: true },
};
const other = {
  name: "edit_board",
  input_schema: timeTool.parameters,
  description: null,
  annotations: null,
};
const listing = {
  type: "mcp_list_tools",
  id: "mcpl_tools",
  server_label,
  tools: [method, other],
  error: null,
};
const call = {
  type: "mcp_call",
  id: "mcp_departure",
  name,
  server_label,
  arguments: args,
  status: "completed",
  approval_request_id: null,
  output: '{"time":"09:35"}',
  error: null,
};
export const proposal = {
  type: "mcp_approval_request",
  server_label,
  id: "mcpr_once",
  arguments: args,
  name,
};
export const permission = {
  type: "mcp_approval_response",
  approval_request_id: proposal.id,
  approve: true,
};
const content = outputMessage(exampleParts, "msg_mcp");
const mark = live(signal("nor", "arguments"), signal("th", "arguments"));
const choice = { type: "mcp", server_label };
const open = { ...remote, require_approval: "never" };

function discovery(error: string | null = null) {
  const first = { ...listing, tools: [] };
  return item(error ? { ...first, error } : listing, first, [
    { type: "response.mcp_list_tools.in_progress", item_id: listing.id },
    {
      type: error
        ? "response.mcp_list_tools.failed"
        : "response.mcp_list_tools.completed",
      item_id: listing.id,
    },
  ]);
}

function invocation(error?: Obj, approved = false) {
  const item_id = call.id;
  const start = {
    ...call,
    status: "in_progress",
    arguments: "",
    output: null,
    approval_request_id: approved ? proposal.id : null,
  };
  const full = {
    ...call,
    approval_request_id: start.approval_request_id,
    ...(error ? { status: "failed", error, output: null } : {}),
  };
  return item(full, start, [
    { type: "response.mcp_call.in_progress", item_id },
    {
      type: "response.mcp_call_arguments.delta",
      item_id,
      delta: '{"port":"nor',
    },
    { type: "response.mcp_call_arguments.delta", item_id, delta: 'th"}' },
    { type: "response.mcp_call_arguments.done", item_id, arguments: args },
    {
      type: error ? "response.mcp_call.failed" : "response.mcp_call.completed",
      item_id,
    },
  ]);
}

function* configuration(): Plan {
  const choices = {
    label: choice,
    tool: { ...choice, name },
    nullable: { ...choice, name: null },
  };
  for (const [tag, tool_choice] of Object.entries(choices)) {
    const wire = responses(
      ask({ tools: [open], tool_choice }),
      [discovery(), invocation(), content],
      mark,
    );
    // Sources checked 2026-12-18 · resp.tool.mcp resp.tool.selection
    // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample("mcp/select-" + tag, cap + " resp.tool.selection", wire);
    if (tag === "tool")
      // Sources checked 2026-12-18 · resp.stream.hosted
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      yield* incremental("mcp/call", "resp.stream.hosted", wire);
  }
  const configs: Record<string, Obj> = {
    default: { ...header, server_url: remote.server_url },
    tunnel: { ...header, tunnel_id: "tunnel_fixture_local" },
    names: { ...remote, allowed_tools: [name, other.name] },
    readonly: {
      ...remote,
      allowed_tools: { read_only: true, tool_names: [name] },
    },
    split: {
      ...remote,
      require_approval: {
        always: { read_only: false, tool_names: [other.name] },
        never: { read_only: true, tool_names: [name] },
      },
    },
    headers: {
      ...remote,
      headers: { "X-Catalog": "east", "X-Revision": "001" },
    },
    nullable: {
      ...remote,
      allowed_tools: null,
      require_approval: null,
      headers: null,
    },
    direct: { ...remote, allowed_callers: ["direct"], defer_loading: false },
  };
  for (const [label, tool] of Object.entries(configs)) {
    // Sources checked 2026-12-18 · resp.tool.mcp
    // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
    yield* simple("mcp/" + label, cap, ask({ tools: [tool] }));
  }
  yield* configurationTsMcp();
}

function* configurationTsMcp(): Plan {
  const deferred = { ...open, defer_loading: true };
  const search = {
    type: "tool_search_call",
    id: "ts_mcp",
    execution: "server",
    call_id: null,
    status: "completed",
    arguments: { paths: [server_label] },
  };
  const loaded = {
    type: "tool_search_output",
    id: "tso_mcp",
    execution: "server",
    call_id: null,
    status: "completed",
    tools: [{ ...deferred, allowed_tools: [name] }],
  };
  const tools = [deferred, { type: "tool_search" }];
  // Sources checked 2026-12-18 · resp.tool.mcp resp.tool.search
  // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
  // https://developers.openai.com/api/docs/guides/tools-tool-search
  yield* sample(
    "mcp/discover",
    cap + " resp.tool.search",
    responses(
      ask({ tools }),
      [discovery(), item(search), item(loaded), invocation(), content],
      mark,
    ),
  );
  // Sources checked 2026-12-18 · resp.tool.mcp
  // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
  yield* simple(
    "mcp/discover-replay",
    cap,
    input(
      [
        user(),
        listing,
        search,
        loaded,
        call,
        content.full,
        user("Use the same source."),
      ],
      {
        tools,
        ...stateless,
      },
    ),
  );
  for (const connector_id of [
    "connector_dropbox",
    "connector_gmail",
    "connector_googlecalendar",
    "connector_googledrive",
    "connector_microsoftteams",
    "connector_outlookcalendar",
    "connector_outlookemail",
    "connector_sharepoint",
  ]) {
    const visible = { ...header, connector_id, require_approval: "always" };
    // Sources checked 2026-12-18 · resp.tool.mcp
    // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
    yield* simple(
      "mcp/" + connector_id,
      cap,
      ask(
        {
          tools: [{ ...visible, authorization: "synthetic-connector" }],
        },
        "gpt-5.4",
      ),
      { common: { tools: [visible] } },
      "Connector IDs are deprecated for models released after September 1, 2026. The response omits authorization.",
    );
  }
  // Sources checked 2026-12-18 · resp.tool.mcp
  // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
  yield* invalid(
    "mcp/no-endpoint",
    cap,
    ask({ tools: [header] }),
    "tools[0]",
    "An MCP server requires a URL, tunnel or connector.",
  );
}

function* approvals(): Plan {
  const preview = outputMessage(
    ["Requesting", " confirmation."],
    "msg_request",
    { phase: "commentary" },
  );
  const body = ask({
    store: true,
    tools: [{ ...remote, authorization: "synthetic-first-token" }],
  });
  const gate = live("Requesting", "confirmation");
  const first = responses(body, [discovery(), preview, item(proposal)], gate, {
    id: "resp_permission",
    common: { tools: [remote] },
  });
  for (const approve of [true, false]) {
    const reply = {
      ...permission,
      approve,
      reason: approve ? "The fixture permits a read." : "Declined.",
    };
    const tools = [{ ...remote, authorization: "synthetic-replacement-token" }];
    const items = approve
      ? [invocation(undefined, true), content]
      : [outputMessage(["Read", " cancelled."], "msg_cancel")];
    const proof = approve ? mark : live("Read", "cancelled");
    const body = input([reply], {
      previous_response_id: "resp_permission",
      tools,
    });
    const second = responses(body, items, proof, {
      id: "resp_decided",
      common: { previous_response_id: "resp_permission", tools: [remote] },
    });
    // Sources checked 2026-12-18 · resp.tool.approval resp.tool.mcp
    // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
    yield* sequence("mcp/decision-" + approve, approval + " " + cap, [
      first,
      second,
    ]);
    // Sources checked 2026-12-18 · resp.tool.approval
    // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
    yield* sample(
      "mcp/manual-" + approve,
      approval,
      responses(
        input(
          [
            user(),
            listing,
            preview.full,
            proposal,
            { ...reply, id: "mcpa_once" },
          ],
          { tools, ...stateless },
        ),
        items,
        proof,
        { common: { tools: [remote] } },
      ),
    );
  }
  const atomic = responses(
    ask({ tools: [remote] }),
    [discovery(), item(proposal)],
    { control: "terminal-only" },
  );
  // Sources checked 2026-12-18 · resp.tool.approval
  // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
  yield* sample(
    "mcp/approval-only",
    approval,
    atomic,
    responsesAPI,
    "Approval is atomic. Generation stops while the provider waits for a decision.",
  );
  // Sources checked 2026-12-18 · resp.tool.approval
  // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
  yield* invalid(
    "mcp/foreign-approval",
    approval,
    input(
      [
        user(),
        listing,
        proposal,
        { ...permission, approval_request_id: "mcpr_unknown" },
      ],
      { tools: [remote] },
    ),
    "input[3].approval_request_id",
    "No pending approval has that ID.",
  );
}

function* errors(): Plan {
  const failure = outputMessage(
    ["No timetable", " is available."],
    "msg_failure",
  );
  const lost = responses(
    ask({ tools: [open] }),
    [discovery("No tools available."), failure],
    live("timetable", "available"),
  );
  // Sources checked 2026-12-18 · resp.tool.mcp
  // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
  yield* sample("mcp/list-failed", cap, lost);
  // Sources checked 2026-12-18 · resp.stream.hosted
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental("mcp/discovery-stopped", "resp.stream.hosted", lost);
  const errors = {
    protocol: {
      type: "mcp_protocol_error",
      code: -32602,
      message: "Invalid params",
    },
    execution: {
      type: "mcp_tool_execution_error",
      content: [{ type: "text", text: "Not in service." }],
    },
    http: { type: "http_error", code: 503, message: "Service unavailable." },
  };
  for (const [key, error] of Object.entries(errors)) {
    const result = invocation(error);
    const wire = responses(
      ask({ tools: [open] }),
      [discovery(), result, failure],
      mark,
    );
    // Sources checked 2026-12-18 · resp.tool.approval
    // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
    yield* sample("mcp/error-" + key, approval, wire);
    // Sources checked 2026-12-18 · resp.tool.approval
    // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
    yield* simple(
      "mcp/error-history-" + key,
      approval,
      input(
        [
          user(),
          listing,
          result.full,
          failure.full,
          user("Explain the error."),
        ],
        {
          tools: [open],
          ...stateless,
        },
      ),
    );
    if (key === "execution")
      // Sources checked 2026-12-18 · resp.stream.hosted
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      yield* incremental("mcp/failed", "resp.stream.hosted", wire);
  }
  // Sources checked 2026-12-18 · resp.tool.approval
  // https://developers.openai.com/api/docs/guides/tools-connectors-mcp
  yield* sample(
    "mcp/partial",
    approval,
    responses(
      ask({ tools: [open] }),
      [
        discovery(),
        item({ ...call, status: "incomplete", output: null }),
        content,
      ],
      proof,
    ),
    responsesAPI,
  );
}

export function* mcpTools(): Plan {
  yield* configuration();
  yield* approvals();
  yield* errors();
}
