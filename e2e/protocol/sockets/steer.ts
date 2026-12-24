import {
  check,
  inspect,
  live,
  offer,
  quiet,
  send,
  signal,
  stream,
  ws,
  type Obj,
} from "../contract";
import { type Plan, same } from "../examples";
import { pdfURI } from "../fixtures/media";
import {
  astra,
  customItem,
  functionItem,
  item,
  outputMessage,
  respond,
  responses,
  type Item,
} from "../fixtures/responses";
import { exchange, object } from "../output";
import {
  computer,
  computerCall,
  computerResult,
  patch,
  patchCall,
  patchOutput,
  shell,
  shellCall,
  shellOutput,
} from "../responses/actions";
import {
  ask,
  developer,
  follow,
  input,
  result,
  text,
  timeTool,
  timed,
  user,
  withoutConversation,
} from "../responses/common";
import { automatic } from "../responses/compaction";
import { permission, proposal, remote } from "../responses/mcp";
import { picture, recording } from "../responses/media";
import { betaHeaders, enabled, owned, rootAgent } from "../responses/multi";
import { clockSettings, deadline, reminder } from "../responses/persistent";
import { interactive, notice, successor, type Submission } from "./active";
import {
  type Channel,
  chain,
  continuation,
  events,
  held,
  main,
  make,
  message,
  multiplex,
  socketCase,
  socketPair,
  standard,
} from "./common";

const current = "resp_original";
const newId = "resp_steered";
const lane = { lane: "boats" };
const firstId = "steer_0123456789abcdef0123456789abcdef";
const secondId = "steer_abcdef0123456789abcdef0123456789";
const change = "Prefer the earlier time.";
const before = ["Reading the", " timetable."];
const later = ["Updated answer", " at 09:35."];
const settings = {
  store: false,
  instructions: "Use local times.",
  max_output_tokens: 300,
  max_tool_calls: 3,
  tools: [timeTool],
  reasoning: { effort: "medium" },
};
const returned = {
  reasoning: settings.reasoning,
  max_output_tokens: 300,
  max_tool_calls: 3,
};
const commit = "ws.steer.commit";
const required = "ws.steer.required";
const failed = "ws.steer.failed";

const steer = (input: unknown, previous_response_id = current) => ({
  type: "response.steer",
  previous_response_id,
  input,
});
const accepted = (id = firstId, previous_response_id = current) => ({
  type: "response.steer.accepted",
  steer: { id, previous_response_id },
});
const submission = (
  input: unknown,
  id = firstId,
  previous = current,
): Submission => ({
  body: steer(input, previous),
  ack: accepted(id, previous),
});

function rejection(
  code: string,
  input: unknown,
  id?: string,
  previous_response_id = current,
) {
  return {
    type: "response.steer.failed",
    error: {
      code,
      type: "invalid_request_error",
      message: "Cannot apply this update.",
    },
    steer: { ...(id ? { id } : {}), input, previous_response_id },
  };
}

function first(completed: boolean, persistentMode: boolean) {
  const beginning = persistentMode
    ? Date.parse("2026-12-07T14:00:00Z") / 1000
    : 1_798_000_120;
  const original = persistentMode
    ? { ...settings, ...clockSettings }
    : settings;
  const items = persistentMode
    ? [
        item(deadline("active", "activated")),
        item(reminder("active", "2026-12-07T14:00:00Z")),
      ]
    : [];
  const active = responses(
    ask(original),
    [
      ...items,
      outputMessage(before, "msg_before", {
        phase: completed ? "final_answer" : "commentary",
      }),
    ],
    live("Reading", "timetable"),
    {
      id: current,
      ...(completed ? {} : { status: "incomplete", incomplete: "steered" }),
      created: beginning,
      completed: completed ? beginning + (persistentMode ? 45 : 2) : null,
      common: { ...returned, reasoning: original.reasoning },
    },
  );
  const marks = persistentMode
    ? [
        ...(completed
          ? [item(deadline("fresh", "turn_start", "2026-12-08T14:01:00Z"))]
          : []),
        item(reminder("continued", "2026-12-07T14:01:00Z")),
      ]
    : [];
  const next = responses(
    input([], original),
    [...marks, outputMessage(later, "msg_after", { phase: "final_answer" })],
    live("Updated", "09:35"),
    {
      id: newId,
      created: beginning + (persistentMode ? 60 : 3),
      completed: beginning + (persistentMode ? 100 : 4),
      common: {
        ...returned,
        previous_response_id: current,
        reasoning: original.reasoning,
      },
    },
  );
  return { active, next };
}

function* committed(): Plan {
  const changes: Record<string, unknown> = {
    string: change,
    messages: [
      user("First change."),
      { type: "message", ...user([text("Use the new time.")]) },
    ],
    parts: [
      user([
        text("Check the marked file."),
        picture,
        {
          type: "input_file",
          filename: "chart.pdf",
          file_data: pdfURI,
          detail: "high",
        },
      ]),
    ],
    files: [
      user([
        { type: "input_image", file_id: "file-mark", detail: "original" },
        { type: "input_file", file_id: "file-list" },
        text("Use this list."),
      ]),
    ],
  };
  for (const [tag, value] of Object.entries(changes)) {
    const ch = tag === "string" ? {} : lane;
    const { active, next } = first(false, false);
    const activeSteps = interactive(
      "turn",
      active,
      ch,
      [submission(value)],
      tag === "string" ? { after: 1 } : {},
    );
    // Sources checked 2026-12-18 · ws.steer.commit ws.steer.parts
    // https://developers.openai.com/api/docs/guides/steering
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield socketCase(
      "steer/" + tag,
      commit + " ws.steer.parts",
      tag === "string" ? standard() : multiplex(),
      [
        ...activeSteps.steps,
        quiet("provider"),
        ...activeSteps.finish,
        quiet("provider"),
        ...successor("auto", next, ch),
      ],
      "The accepted input belongs to the server. A native client sends no follow-up create for this successor.",
    );
  }
  for (const completed of [true, false]) {
    const { active, next } = first(completed, true);
    const moving = interactive("persistent", active, lane, [
      submission(change),
    ]);
    // Sources checked 2026-12-18 · resp.persistent.steer ws.steer.race ws.steer.commit
    // https://developers.openai.com/api/docs/guides/persistent-reasoning
    // https://developers.openai.com/api/docs/guides/steering
    yield socketCase(
      "steer/clock-" + (completed ? "new-turn" : "same-turn"),
      "resp.persistent.steer " + (completed ? "ws.steer.race" : commit),
      multiplex(),
      [
        ...moving.steps,
        ...moving.finish,
        quiet("provider"),
        ...successor("continue", next, lane),
      ],
      completed
        ? "The original final answer wins the race. A new turn gets its own deadline."
        : "A mid-turn update retains the original cutoff. No second deadline appears.",
    );
  }
  yield* committedSteerConcurrent();
}

function* committedSteerConcurrent(): Plan {
  const { active, next } = first(true, false);
  const several = interactive("first", active, lane, [
    submission(change),
    submission("Show directions too.", secondId),
  ]);
  const other = held("other", make("independent", { lane: "other" }));
  // Sources checked 2026-12-18 · ws.steer.multiple ws.steer.race live.interleave
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://developers.openai.com/api/docs/guides/steering
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase(
    "steer/concurrent",
    "ws.steer.multiple ws.steer.race live.interleave",
    multiplex(),
    [
      ...other.start,
      ...several.steps,
      ...other.finish,
      ...several.finish,
      quiet("provider"),
      ...successor("committed", next, lane),
      ...exchange(
        "live",
        continuation("final", "independent", { lane: "other" }, 2),
      ),
    ],
  );
  const initial = first(false, false);
  const batch = interactive("before", initial.active, lane, [
    submission(change),
  ]);
  const id = "resp_chain_3";
  const nextMessage = "Show a second route.";
  const again = interactive("auto", initial.next, lane, [
    submission(nextMessage, secondId, newId),
  ]);
  const subsequent = respond(
    ask(settings),
    ["Second route", " at 09:47."],
    {
      id,
      common: { ...returned, previous_response_id: newId },
      created: Number(initial.next.result.completed_at) + 1,
      completed: Number(initial.next.result.completed_at) + 4,
    },
    "msg_third",
  );
  // Sources checked 2026-12-18 · ws.steer.commit ws.steer.multiple
  // https://developers.openai.com/api/docs/guides/steering
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase(
    "steer/successor",
    commit + " ws.steer.multiple",
    multiplex(),
    [
      ...batch.steps,
      ...batch.finish,
      { op: "listen", key: "auto", socket: main, lane: lane.lane },
      { op: "push", key: "auto", socket: main, lane: lane.lane },
      ...again.steps.slice(2),
      ...again.finish,
      ...successor("third", subsequent, lane),
    ],
    "Steer the successor only after the server announces the successor's own ID.",
  );
}

interface Requirement {
  name: string;
  call: Item;
  tool: Obj;
  stub: Obj;
  output: Obj;
}

const safety = [
  {
    id: "action_wait",
    code: "sensitive_domain",
    message: "Confirm use of the sample.",
  },
];
const raw = { type: "custom", name: "inspect_note" };
const search = {
  type: "tool_search",
  execution: "client",
  parameters: {
    type: "object",
    properties: { goal: { type: "string" } },
    required: ["goal"],
    additionalProperties: false,
  },
};
export const needs: Requirement[] = [
  {
    name: "function",
    tool: timeTool,
    call: functionItem("fc_time", "call_time", timeTool.name, [
      '{"port":"nor',
      'th"}',
    ]),
    stub: {
      type: "function_call_output",
      call_id: "call_time",
      name: timeTool.name,
    },
    output: { ...result("time"), name: timeTool.name },
  },
  {
    name: "custom",
    tool: raw,
    call: customItem("ctc_req", "call_note", raw.name, ["note ", "one"]),
    stub: { type: "custom_tool_call_output", call_id: "call_note" },
    output: {
      type: "custom_tool_call_output",
      call_id: "call_note",
      output: "North.",
    },
  },
  {
    name: "computer",
    tool: computer,
    call: item({ ...computerCall, pending_safety_checks: safety }),
    stub: { type: "computer_call_output", call_id: computerCall.call_id },
    output: { ...computerResult, acknowledged_safety_checks: safety },
  },
  {
    name: "shell",
    tool: shell,
    call: item(shellCall),
    stub: { type: "shell_call_output", call_id: shellCall.call_id },
    output: shellOutput,
  },
  {
    name: "patch",
    tool: patch,
    call: item(patchCall),
    stub: { type: "apply_patch_call_output", call_id: patchCall.call_id },
    output: patchOutput,
  },
  {
    name: "search",
    tool: search,
    call: item({
      id: "ts_one",
      type: "tool_search_call",
      call_id: "call_search",
      execution: "client",
      status: "completed",
      arguments: { goal: "Find a schedule." },
    }),
    stub: {
      type: "tool_search_output",
      call_id: "call_search",
      execution: "client",
    },
    output: {
      type: "tool_search_output",
      call_id: "call_search",
      execution: "client",
      tools: [timeTool],
    },
  },
  {
    name: "approval",
    tool: remote,
    call: item(proposal),
    stub: { type: "mcp_approval_response", approval_request_id: proposal.id },
    output: permission,
  },
];

function waiting(set: Requirement[]) {
  const tools = set.map((entry) => entry.tool);
  const intro = outputMessage(before, "msg_tool_steer", {
    phase: "commentary",
  });
  const active = responses(
    ask({ ...settings, tools }),
    [intro, ...set.map((entry) => entry.call)],
    live("Reading", "timetable"),
    { id: current, common: returned },
  );
  const body = input([...set.map((entry) => entry.output), user(follow)], {
    store: false,
    previous_response_id: current,
    tools,
    instructions: "Display both schedules.",
    max_output_tokens: 2048,
  });
  const next = timed(
    respond(
      body,
      later,
      {
        id: newId,
        common: {
          previous_response_id: current,
          max_output_tokens: 2048,
        },
      },
      "msg_explicit",
    ),
    3,
  );
  return { active, next };
}

function pending(
  id: string,
  set: Requirement[],
  sequence_number: number,
  reason = "waiting_for_required_input",
) {
  return {
    type: "response.steer.pending",
    sequence_number,
    reason,
    required_input: set.map((entry) => entry.stub),
    steer: { id, previous_response_id: current },
  };
}

function* delayed(): Plan {
  for (const entry of needs) {
    const { active, next } = waiting([entry]);
    const first = interactive("ask", active, lane, [submission(change)]);
    const status = pending(firstId, [entry], first.next);
    // Sources checked 2026-12-18 · ws.steer.required ws.steer.pending
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://developers.openai.com/api/docs/guides/steering
    yield socketCase(
      "steer/required-" + entry.name,
      required + " ws.steer.pending",
      multiplex(),
      [
        ...first.steps,
        ...first.finish,
        ...notice("pending", [status], lane),
        quiet("provider"),
        ...exchange("explicit", socketPair(next, lane)),
        quiet("provider"),
      ],
    );
  }
  const both = needs.slice(0, 2);
  const { active, next } = waiting(both);
  for (const mode of ["early", "pending", "unknown"]) {
    const earlier = interactive("client-tool", active, lane, [
      submission(change),
      submission([user("One line.")], secondId),
    ]);
    const reason = mode === "unknown" ? "new_wait_state" : undefined;
    const notices = [
      pending(firstId, both, earlier.next, reason),
      pending(secondId, both, earlier.next + 1, reason),
    ];
    // Sources checked 2026-12-18 · ws.steer.pending ws.steer.multiple
    // https://developers.openai.com/api/docs/guides/steering
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield socketCase(
      "steer/multiple-" + mode,
      "ws.steer.pending ws.steer.multiple",
      multiplex(),
      [
        ...earlier.steps,
        ...earlier.finish,
        ...(mode === "early" ? [] : notice("both", notices, lane)),
        ...exchange("once", socketPair(next, lane)),
        quiet("provider"),
      ],
      "The same two tool results satisfy both steers. Exactly one continuation carries them in call order.",
    );
  }
}

function* rejections(): Plan {
  const badInput: Record<string, unknown> = {
    empty: [],
    role: [developer("Reorder the list.")],
    assistant: [{ role: "assistant", content: change }],
    extra: [{ ...user(), status: "completed" }],
    output: [result("local")],
    audio: [user([recording])],
    old: [{ type: "item_reference", id: "msg_old" }],
  };
  for (const [tag, input] of Object.entries(badInput)) {
    const first = respond(ask(settings), before, {
      id: current,
      common: returned,
    });
    const op = { body: steer(input), ack: rejection("invalid_input", input) };
    const dialog = interactive("turn", first, lane, [op]);
    // Sources checked 2026-12-18 · ws.steer.failed
    // https://developers.openai.com/api/docs/guides/steering
    yield socketCase(
      "steer/invalid-" + tag,
      failed,
      multiplex(),
      [...dialog.steps, ...dialog.finish, quiet("provider")],
      "The mock returns the uncommitted input in a failed acknowledgment. The original turn still completes.",
    );
  }
  for (const [tag, extra] of Object.entries({
    lane: { stream_id: lane.lane },
    settings: { max_output_tokens: 513 },
  })) {
    const original = respond(ask(settings), before, { id: current });
    const op = {
      body: { ...steer(change), ...extra },
      ack: rejection("invalid_input", change),
    };
    const dialog = interactive("turn", original, lane, [op]);
    // Sources checked 2026-12-18 · ws.steer.failed
    // https://developers.openai.com/api/docs/guides/steering
    yield socketCase("steer/field-" + tag, failed, multiplex(), [
      ...dialog.steps,
      ...dialog.finish,
    ]);
  }
  const policies: Record<string, Obj> = {
    compaction: { context_management: automatic },
    conversation: { conversation: "conv_lanes", store: true },
    agents: { multi_agent: enabled },
    unsupported: { model: "gpt-5.6-sol" },
  };
  for (const [name, extra] of Object.entries(policies)) {
    const model = String(extra.model ?? astra);
    const ch: Channel =
      name === "agents" ? { ...lane, headers: betaHeaders } : lane;
    const body = ask({ store: false, ...extra }, model);
    const active = responses(
      body,
      [
        outputMessage(
          before,
          "msg_b",
          name === "agents" ? { agent: rootAgent } : {},
        ),
      ],
      live("Reading", "timetable"),
      { id: current },
    );
    const first = interactive(
      "incompatible",
      name === "agents" ? owned(active) : active,
      ch,
      [
        {
          body: steer(change),
          ack: rejection("steering_not_supported", change),
        },
      ],
    );
    // Sources checked 2026-12-18 · ws.steer.required ws.steer.failed
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://developers.openai.com/api/docs/guides/steering
    const spec = socketCase(
      "steer/incompatible-" + name,
      required + " " + failed,
      multiplex(false, model),
      [...first.steps, ...first.finish, quiet("provider")],
    );
    // The turn never starts, so there is nothing to steer.
    yield name === "conversation"
      ? withoutConversation(
          { ...spec, steps: first.steps.slice(0, 1) },
          (reply) =>
            events(
              reply.feed!.frames.map((frame) => object(frame.data)),
              lane.lane,
            ),
        )
      : spec;
  }
  yield* rejectionsSteer();
}

function* rejectionsSteer(): Plan {
  for (const code of ["future_steer_error"]) {
    const wire = respond(ask(settings), before, { id: current });
    const denied = interactive("busy", wire, lane, [
      { body: steer(change), ack: rejection(code, change) },
    ]);
    // Sources checked 2026-12-18 · ws.steer.failed
    // https://developers.openai.com/api/docs/guides/steering
    yield socketCase(
      "steer/" + code,
      failed,
      multiplex(),
      [...denied.steps, ...denied.finish, quiet("provider")],
      "The provider owns admission and returns the original input without an allocated steering ID.",
    );
  }
  for (const code of [
    "response_already_completed",
    "response_not_active",
    "response_not_found",
  ]) {
    const missing = code === "response_not_found";
    const ch = missing ? {} : lane;
    const reply = { ...rejection(code, change), sequence_number: 32 };
    const request = message(steer(change), ch, missing ? "" : lane.lane);
    const rejected = same(
      request,
      events([reply], missing ? undefined : lane.lane),
      { control: "rejected" },
    );
    const prior = socketPair(respond(ask(), before, { id: current }), lane);
    // Sources checked 2026-12-18 · ws.steer.failed
    // https://developers.openai.com/api/docs/guides/steering
    yield chain(
      "steer/" + code,
      failed,
      multiplex(),
      missing ? [rejected] : [prior, rejected],
    );
  }
  const initial = first(false, false);
  const busy = interactive("queue", initial.active, lane, [
    submission(change),
    {
      body: steer("Second update."),
      ack: rejection("too_many_pending_steers", "Second update."),
    },
  ]);
  // Sources checked 2026-12-18 · ws.steer.failed ws.steer.multiple
  // https://developers.openai.com/api/docs/guides/steering
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase(
    "steer/too-many-pending",
    failed + " ws.steer.multiple",
    multiplex(),
    [
      ...busy.steps,
      ...busy.finish,
      ...successor("firstOnly", initial.next, lane),
    ],
    "The mock queue has room for one update. The protocol does not mandate that capacity.",
  );
  const { active } = first(true, false);
  const acceptedThenLost = interactive("active", active, lane, [
    submission(change),
  ]);
  const final = {
    ...rejection("successor_creation_failed", change, firstId),
    sequence_number: acceptedThenLost.next,
  };
  // Sources checked 2026-12-18 · ws.steer.failed
  // https://developers.openai.com/api/docs/guides/steering
  yield socketCase(
    "steer/not-committed",
    failed,
    multiplex(),
    [
      ...acceptedThenLost.steps,
      ...acceptedThenLost.finish,
      ...notice("lost", [final], lane),
      quiet("provider"),
      ...exchange(
        "manual",
        make(
          "manual",
          lane,
          { previous_response_id: current, input: [user(change)] },
          2,
        ),
      ),
    ],
    "The server returns the accepted ID and uncommitted input. The client can now submit the input explicitly.",
  );
}

function* interrupted(): Plan {
  const original = respond(ask(settings), before, {
    id: current,
    common: returned,
  });
  const active = interactive("inflight", original, lane, [submission(change)]);
  const closed = stream("ws", [], { disconnect: true });
  const pre = held("before", socketPair(original, lane));
  const incomplete = stream("ws", pre.tail.feed!.frames, { disconnect: true });
  const complete = stream("ws", [...pre.visible, ...pre.tail.feed!.frames], {
    disconnect: true,
  });
  const op = message(steer(change), lane, lane.lane);
  // Sources checked 2026-12-18 · ws.steer.failed
  // https://developers.openai.com/api/docs/guides/steering
  yield socketCase(
    "steer/lost-before-ack",
    failed,
    multiplex(),
    [
      ...pre.start,
      send("steer", op),
      inspect("steer", op),
      offer("steer", ws()),
      check("steer", ws(), "no-output"),
      offer("before", incomplete, "tail"),
      check("before", complete),
      quiet("provider", undefined, undefined, 250),
      ...exchange(
        "fresh",
        make(
          "fresh",
          { socket: "again", lane: lane.lane },
          { previous_response_id: null },
          2,
        ),
      ),
    ],
    "No steering acknowledgment arrives. Completion of the original response does not establish steering acceptance.",
  );
  // Sources checked 2026-12-18 · ws.steer.failed
  // https://developers.openai.com/api/docs/guides/steering
  yield socketCase(
    "steer/lost-after-ack",
    failed,
    multiplex(),
    [
      ...active.steps,
      ...active.finish,
      { op: "listen", key: "unknown", socket: main, lane: lane.lane },
      { op: "push", key: "unknown", socket: main, lane: lane.lane },
      offer("unknown", closed),
      check("unknown", closed, "interrupted"),
      quiet("provider", undefined, undefined, 250),
      ...exchange(
        "reconnect",
        make("reconnect", { socket: "again", lane: lane.lane }, {}, 2),
      ),
    ],
    "An accepted steer can lose its connection before the automatic successor is created. Do not retry automatically.",
  );
}

export function* steering(): Plan {
  yield* committed();
  yield* delayed();
  yield* rejections();
  yield* interrupted();
  yield* duringHostedTool();
}

function* duringHostedTool(): Plan {
  const item_id = "ci_steering";
  const full = {
    id: item_id,
    type: "code_interpreter_call",
    code: "print('north')",
    status: "completed",
    container_id: "cntr_steer",
    outputs: [{ type: "logs", logs: "north\n" }],
  };
  const hosted = item(
    full,
    { ...full, code: null, outputs: null, status: "in_progress" },
    [
      { type: "response.code_interpreter_call.in_progress", item_id },
      {
        type: "response.code_interpreter_call_code.delta",
        item_id,
        delta: "print(",
      },
      {
        type: "response.code_interpreter_call_code.delta",
        item_id,
        delta: "'north')",
      },
      {
        type: "response.code_interpreter_call_code.done",
        item_id,
        code: full.code,
      },
      { type: "response.code_interpreter_call.interpreting", item_id },
      { type: "response.code_interpreter_call.completed", item_id },
    ],
  );
  const body = ask({
    store: false,
    include: ["code_interpreter_call.outputs"],
    tools: [{ type: "code_interpreter", container: { type: "auto" } }],
  });
  const interrupted = responses(
    body,
    [hosted],
    live(signal("print", "code"), signal("north", "code")),
    {
      id: current,
      status: "incomplete",
      incomplete: "steered",
    },
  );
  const active = interactive(
    "hosted",
    interrupted,
    lane,
    [submission(change)],
    { after: 4 },
  );
  const next = timed(
    respond(body, later, {
      id: newId,
      common: { previous_response_id: current },
    }),
    1,
  );
  // Sources checked 2026-12-18 · ws.steer.commit resp.stream.hosted
  // https://developers.openai.com/api/docs/guides/steering
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield socketCase(
    "steer/hosted-boundary",
    commit + " resp.stream.hosted",
    multiplex(),
    [
      ...active.steps,
      ...active.finish,
      quiet("provider"),
      ...successor("continued", next, lane),
    ],
    "The hosted call reaches its safe boundary before the steered terminal. No client tool output is due.",
  );
}
