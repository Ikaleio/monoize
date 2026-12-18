import { json, quiet, specimen, type Obj } from "../../contract";
import { type Plan, generationRequest, same } from "../../examples";
import { exchange } from "../../output";
import { text } from "../../responses/common";
import { codexTarget } from "../codex-target";
import {
  api,
  backend,
  basic,
  initial,
  internal,
  model,
  pair,
  requestBody,
  turnId,
} from "./common";
import { call, free, record } from "./history";

const cap = "cx.history.private";
const task = "mcp__codex_apps__get_board";
const resource = { type: "schedule", id: "test_board_1" };
const evidence = {
  "openai/resource_access": {
    resource_coverage: "complete",
    resources: [resource],
  },
};
const provenance = {
  ...evidence,
  "example/extension": { revision: 0, nullable: null, stale: false },
};
const tool = {
  type: "function",
  name: task,
  description: "Read one schedule record.",
  strict: false,
  parameters: {
    type: "object",
    properties: { id: { type: "string" } },
    required: ["id"],
    additionalProperties: false,
  },
};
const direct = { ...call, name: task, arguments: '{"id":"test_board_1"}' };
const sample = { name: task, arguments: { id: resource.id } };
const body = {
  content: [{ type: "text", text: "The board reads 09:35." }],
  structuredContent: {
    result: { value: "09:35", offset: null },
    order: [1, 2, 0],
  },
};
const observed = {
  ...sample,
  tool_result_sources: [resource],
  tool_result_metadata: provenance,
};
const withBody = { ...observed, tool_result: body };

function directOutput(rows: Obj[], complete?: boolean) {
  return {
    ...record,
    name: task,
    [internal]: {
      turn_id: turnId,
      executed_tool_calls: rows,
      ...(complete === undefined ? {} : { tool_calls_complete: complete }),
    },
  };
}

const run = {
  ...free,
  name: "exec",
  description: "Evaluate the sample in Code Mode.",
  format: {
    type: "grammar",
    syntax: "lark",
    definition: String.raw`
start: pragma_source | plain_source
pragma_source: PRAGMA_LINE NEWLINE SOURCE
plain_source: SOURCE

PRAGMA_LINE: /[ \t]*\/\/ @exec:[^\r\n]*/
NEWLINE: /\r?\n/
SOURCE: /[\s\S]+/
`,
  },
};
const wait = {
  type: "function",
  name: "wait",
  strict: false,
  description: "Receive a pending result.",
  parameters: {
    type: "object",
    properties: {
      cell_id: { type: "string" },
      yield_time_ms: { type: "number" },
      max_tokens: { type: "number" },
      terminate: { type: "boolean" },
    },
    required: ["cell_id"],
    additionalProperties: false,
  },
};
export const cellTools = [run, wait];
export const cellCall = {
  type: "custom_tool_call",
  call_id: "call_exec",
  id: "ctc_cell",
  name: "exec",
  input: 'text(await tools.mcp__codex_apps__get_board({id:"test_board_1"}))',
  status: "completed",
};
export const poll = {
  type: "function_call",
  call_id: "call_wait",
  id: "fc_check",
  name: "wait",
  arguments: '{"cell_id":"7","yield_time_ms":100}',
  status: "completed",
};
const running = text(
  "Script running with cell ID 7\nWall time 0.1 seconds\nOutput:\n",
);
const finished = text("Script completed\nWall time 0.2 seconds\nOutput:\n");
const cell = { cell_id: "call_exec", turn_id: turnId };
export const observedTask = observed;
export const pendingResult = {
  type: "custom_tool_call_output",
  call_id: "call_exec",
  name: "exec",
  output: [running, text("Reading the schedule.")],
  [internal]: { ...cell, executed_tool_calls: [sample] },
};
export const lateResult = {
  ...pendingResult,
  [internal]: { ...cell, executed_tool_calls: [observed] },
};
export const ready = {
  type: "function_call_output",
  call_id: "call_wait",
  name: "wait",
  output: [finished, text("09:35")],
  [internal]: { ...cell, executed_tool_calls: [], tool_calls_complete: true },
};

function* directResults(): Plan {
  for (const [tag, row] of Object.entries({
    complete: withBody,
    projected: { ...observed, tool_result: { content: body.content } },
    sourceOnly: { ...sample, tool_result_sources: [resource] },
    metadataOnly: { ...sample, tool_result_metadata: provenance },
    emptySource: { ...sample, tool_result_sources: [] },
    parseFailed: {
      ...sample,
      tool_result_sources: [{ type: "parse_failed", id: "" }],
    },
    resourceOnly: { ...sample, tool_result_metadata: evidence },
    explicitNull: { ...sample, tool_result_metadata: null },
    empty: { ...sample, tool_result_metadata: {} },
    noObservation: sample,
    omitted: {
      ...sample,
      tool_result_metadata: "omitted_due_to_size_limit (overage_bytes=49)",
    },
    oldOmitted: {
      ...sample,
      tool_result_metadata: "omitted_due_to_size_limit",
    },
    maximumSources: {
      ...sample,
      tool_result_sources: Array.from({ length: 32 }, (_, i) => ({
        type: "a".repeat(128),
        id: "港".repeat(42) + String(i).padStart(2, "0"),
      })),
    },
  })) {
    // Sources checked 2026-12-18 · cx.history.private
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
    yield* basic(
      "private/direct-" + tag,
      cap,
      { tools: [tool], input: [...initial, direct, directOutput([row], true)] },
      {},
      "Trusted ChatGPT OAuth shape with synthetic data. Attachments require the same active owner and turn with connector capture enabled.",
    );
  }
  const metadata = {
    ...sample,
    tool_result_metadata: evidence,
    arguments: {
      _codex_executed_tool_call_truncated: {
        original_bytes: 12000,
        max_bytes: 8192,
      },
    },
  };
  // Sources checked 2026-12-18 · cx.history.private
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
  yield* basic(
    "private/arguments-truncated",
    cap,
    {
      tools: [tool],
      input: [
        ...initial,
        { ...direct, arguments: JSON.stringify({ id: "A".repeat(11991) }) },
        directOutput([metadata], true),
      ],
    },
    {},
    "Compatibility probe for a reduced request. The byte allowance is synthetic and is not a per-call fixed limit.",
  );
  const wrapped = {
    _codex_executed_tool_call_truncated: { data: "literal argument" },
  };
  // Sources checked 2026-12-18 · cx.history.private
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
  yield* basic("private/literal-marker", cap, {
    tools: [tool],
    input: [
      ...initial,
      { ...direct, arguments: JSON.stringify(wrapped) },
      directOutput(
        [{ ...sample, arguments: { _codex_executed_tool_call_raw: wrapped } }],
        true,
      ),
    ],
  });
}

function* cells(): Plan {
  const nested = {
    ...withBody,
    tool_result_call_id: "exec-8113b224-028f-4c14-a428-0d414e1f9c9c",
  };
  const remote = {
    ...sample,
    arguments: { id: "test_board_2" },
    tool_result_call_id: "exec-c8d068e8-59b9-4069-9477-da2e61cf6a12",
    tool_result: { content: [{ type: "text", text: "Another result." }] },
  };
  const summary = {
    ...pendingResult,
    id: "ctco_nested",
    output: [finished, text("North"), text("South")],
    [internal]: {
      ...cell,
      executed_tool_calls: [nested, remote],
      tool_calls_complete: true,
    },
  };
  const two = {
    ...cellCall,
    input:
      cellCall.input +
      '\ntext(await tools.mcp__codex_apps__get_board({id:"test_board_2"}))',
  };
  // Sources checked 2026-12-18 · cx.history.private
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
  yield* basic("private/two-nested", cap, {
    tools: cellTools,
    input: [...initial, two, summary],
  });
  // Sources checked 2026-12-18 · cx.history.private
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
  yield* basic("private/yield", cap, {
    tools: cellTools,
    input: [...initial, cellCall, pendingResult],
  });
  // Sources checked 2026-12-18 · cx.history.private
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
  yield* basic("private/completed", cap, {
    tools: cellTools,
    input: [...initial, cellCall, lateResult, poll, ready],
  });
  const follow = {
    ...poll,
    id: "fc_later",
    call_id: "call_wait_again",
    arguments: '{"cell_id":"7","terminate":true}',
  };
  const delivered = {
    ...ready,
    id: "fco_nested",
    call_id: follow.call_id,
    [internal]: {
      ...cell,
      executed_tool_calls: [remote],
      tool_calls_complete: true,
    },
  };
  const earlier = {
    type: "function_call_output",
    call_id: poll.call_id,
    name: "wait",
    output: [running],
  };
  // Sources checked 2026-12-18 · cx.history.private
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
  yield* basic(
    "private/repeated-wait",
    cap,
    {
      tools: cellTools,
      input: [...initial, two, lateResult, poll, earlier, follow, delivered],
    },
    {},
    "A later wait uses its own call ID. The original execution ID remains the cell identity.",
  );
  yield* cellsPrivateInventory();
}

function* cellsPrivateInventory(): Plan {
  const truncated = {
    name: "abbreviated",
    arguments: {
      _codex_executed_tool_call_truncated: {
        original_bytes: 52000,
        max_bytes: 4096,
        omitted_calls: 7,
        original_name_bytes: 4097,
      },
    },
  };
  for (const [tag, fields] of Object.entries({
    disabled: {},
    noCalls: { ...cell, executed_tool_calls: [], tool_calls_complete: true },
    reduced: { ...cell, executed_tool_calls: [truncated] },
    partial: { ...cell, executed_tool_calls: [sample] },
  })) {
    const output = {
      type: "custom_tool_call_output",
      call_id: cellCall.call_id,
      output: "[]",
      ...(tag === "disabled" ? {} : { [internal]: fields }),
    };
    // Sources checked 2026-12-18 · cx.history.private
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
    yield* basic("private/inventory-" + tag, cap, {
      tools: cellTools,
      input: [
        ...initial,
        { ...cellCall, input: tag === "noCalls" ? "text([])" : cellCall.input },
        output,
      ],
    });
  }
}

function* redirect(): Plan {
  const target = codexTarget(model, "sse", "sse");
  const enriched = requestBody("sse", {
    tools: [tool],
    input: [...initial, direct, directOutput([withBody], true)],
  });
  const clean = requestBody("sse", {
    tools: [tool],
    input: [...initial, direct, directOutput([observed], true)],
  });
  for (const status of [307, 308]) {
    const req = generationRequest("sse", api("sse"), { body: enriched });
    const reply = json(
      { error: { type: "redirect", message: "Change routing." } },
      status,
      {
        location: "{{origin}}/other-provider",
      },
    );
    const first = same(
      req,
      reply,
      { control: "rejected" },
      { ...req, path: "/backend-api/codex/responses" },
    );
    // Sources checked 2026-12-18 · cx.redirect cx.history.private
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/responses.rs#L111-L148
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
    yield specimen(
      "codex/redirect/" + status,
      "cx.redirect " + cap,
      "sse",
      target,
      [
        ...exchange("redirect", first),
        quiet("provider"),
        ...exchange("clean", pair("sse", backend(clean))),
      ],
      "The client retries at the original endpoint without the private attachment. No request may follow the redirect automatically.",
    );
  }
}

export function* privateResults(): Plan {
  yield* directResults();
  yield* cells();
  yield* redirect();
  yield* noPrivateBody();
}

function* noPrivateBody(): Plan {
  const input = [...initial, direct, directOutput([observed], true)];
  const setup = requestBody("ws", { generate: false, tools: [tool], input });
  const silent = backend(
    setup,
    [],
    { control: "no-output" },
    { id: "resp_no_results", usage: null },
  );
  // Sources checked 2026-12-18 · cx.history.private cx.warmup
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield specimen(
    "codex/ws/no-private-warmup",
    cap + " cx.warmup",
    "ws",
    codexTarget(model, "ws", "ws"),
    exchange("warm", pair("ws", silent)),
    "The prewarm copy has neither tool_result nor a nested execution ID.",
  );
  // Sources checked 2026-12-18 · cx.history.private
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/executed_tool_calls.rs
  yield* basic(
    "private/replay-without-body",
    cap,
    { tools: [tool], input },
    {},
    "A retained observation is not a transferable result body. The new owner does not receive private contents.",
  );
}
