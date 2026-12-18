import {
  both,
  json,
  live,
  request,
  responseModes,
  signal,
  type Mode,
  type Obj,
} from "../contract";
import {
  type Generation,
  type Interface,
  type Plan,
  nativeGeneration,
  responsesTarget,
  same,
  single,
  variants,
} from "../examples";
import { openaiError } from "../fixtures/errors";
import { rejected } from "../fixtures/failure";
import {
  astra,
  functionItem,
  item,
  itemEvents,
  numbered,
  outputMessage,
  respond,
  responses,
  type Item,
} from "../fixtures/responses";
import {
  ask,
  developer,
  exampleParts,
  input,
  model62,
  result,
  timeTool,
  user,
} from "./common";
import { automatic, compactItem, compacted, longText } from "./compaction";
import { videoSource } from "./media";
import { stateless } from "./reasoning";
import { http } from "./state";

export const betaHeaders = { "openai-beta": "responses_multi_agent=v1" };
export const betaAPI = (mode: Mode): Interface => ({
  family: "responses",
  headers: betaHeaders,
  path: mode === "ws" ? "/v1/responses" : "/v1/responses?beta=true",
});
export const rootAgent = { agent_name: "/root" };
export const child = { agent_name: "/root/north" };
export const sibling = { agent_name: "/root/south" };
const grandchild = { agent_name: "/root/north/editor" };
export const enabled = { enabled: true, max_concurrent_subagents: 3 };
type Agent = typeof rootAgent;

/** Response-level events describe the whole tree. Only attribute events that belong to an item. */
export function owned(wire: Generation): Generation {
  const output = wire.result.output as Obj[];
  const events = wire.events.map((event) => {
    const agent =
      typeof event.output_index === "number"
        ? output[event.output_index]?.agent
        : undefined;
    return agent ? { ...event, agent } : event;
  });
  return { ...wire, events };
}

export function attributed(record: Item, agent: Agent): Item {
  return {
    ...record,
    added: { ...record.added, agent },
    full: { ...record.full, agent },
  };
}

function action(
  id: string,
  agent: Agent,
  name: string,
  args: Obj,
  result: Obj,
): Item[] {
  const call_id = "call_" + id;
  return [
    item({
      type: "multi_agent_call",
      id: "mac_" + id,
      call_id,
      action: name,
      arguments: JSON.stringify(args),
      agent,
    }),
    item({
      type: "multi_agent_call_output",
      id: "maco_" + id,
      call_id,
      action: name,
      agent,
      output: [
        {
          type: "output_text",
          text: JSON.stringify(result),
          annotations: [],
          logprobs: [],
        },
      ],
    }),
  ];
}

export function spawn(
  id: string,
  agent: Agent,
  task_name: string,
  fork_turns = "all",
) {
  return action(
    id,
    agent,
    "spawn_agent",
    { task_name, fork_turns, message: "enc_task_" + id },
    { task_name: agent.agent_name + "/" + task_name },
  );
}

export function mailbox(id: string, author: Agent, recipient: Agent) {
  return item({
    type: "agent_message",
    id: "amsg_" + id,
    author: author.agent_name,
    recipient: recipient.agent_name,
    agent: recipient,
    content: [
      { type: "encrypted_content", encrypted_content: "enc_message_" + id },
    ],
  });
}

const rootAnswer = outputMessage(["North at", " 09:35."], "msg_root", {
  phase: "final_answer",
  agent: rootAgent,
});
const cap = "resp.multi";
const restrictions = "resp.multi.limits";
const prompt = [
  developer("Use separate agents for the two piers."),
  user("Compare the sample schedules."),
];
export const betaBody = (extra: Obj = {}, model = astra) =>
  input(prompt, { multi_agent: enabled, tools: [timeTool], ...extra }, model);

function together(id: string, covers: string, wire: Generation, note?: string) {
  return variants(
    "responses/multi/" + id,
    covers,
    responseModes,
    (mode) => responsesTarget(String(wire.body.model), mode),
    (mode) => nativeGeneration(mode, betaAPI(mode), owned(wire)),
    note,
  );
}

function* identities(): Plan {
  const cases = [
    ...spawn("north", rootAgent, "north"),
    ...spawn("south", rootAgent, "south", "none"),
    ...spawn("editor", child, "editor"),
    ...action(
      "contact",
      rootAgent,
      "send_message",
      { target: child.agent_name, message: "enc_additional" },
      { sent: true },
    ),
    outputMessage(["North pier ", "has a row."], "msg_child", {
      phase: "commentary",
      agent: child,
    }),
    ...action(
      "observe",
      rootAgent,
      "list_agents",
      { path_prefix: "/root/north" },
      {
        agents: [
          {
            agent_name: child.agent_name,
            status: "running",
            last_task_message: "enc_task_north",
          },
          {
            agent_name: grandchild.agent_name,
            status: "running",
            last_task_message: "enc_task_editor",
          },
        ],
      },
    ),
    ...action(
      "stop",
      child,
      "interrupt_agent",
      { target: grandchild.agent_name },
      { status: "running" },
    ),
    ...action(
      "restart",
      child,
      "followup_task",
      { target: grandchild.agent_name, message: "enc_new_task" },
      { task_name: grandchild.agent_name },
    ),
    ...action(
      "wait",
      rootAgent,
      "wait_agent",
      { timeout_ms: 30000 },
      { updates: [child.agent_name] },
    ),
    mailbox("author", grandchild, child),
    mailbox("reply", child, rootAgent),
    mailbox("other", sibling, rootAgent),
    rootAnswer,
  ];
  yield* identitiesAllActions(cases);
  for (const [tag, multi_agent] of Object.entries({
    defaults: { enabled: true },
    one: { enabled: true, max_concurrent_subagents: 1 },
    many: { enabled: true, max_concurrent_subagents: 64 },
  }))
    // Sources checked 2026-12-18 · resp.multi
    // https://developers.openai.com/api/docs/guides/responses-multi-agent
    yield* together(
      "concurrency-" + tag,
      cap,
      responses(
        betaBody({ multi_agent }),
        [rootAnswer],
        live("North", "09:35"),
      ),
    );
  for (const [tag, multi_agent] of Object.entries({
    disabled: { enabled: false },
    nullable: null,
  }))
    // Sources checked 2026-12-18 · resp.multi
    // https://developers.openai.com/api/docs/guides/responses-multi-agent
    yield* together(
      "setting-" + tag,
      cap,
      respond(ask({ multi_agent }), exampleParts),
    );
  for (const model of [
    model62,
    "gpt-6.2-sol",
    "gpt-6.1-sol",
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
  ]) {
    // Sources checked 2026-12-18 · resp.multi
    // https://developers.openai.com/api/docs/guides/responses-multi-agent
    yield* together(
      "model-" + model,
      cap,
      responses(betaBody({}, model), [rootAnswer], live("North", "09:35")),
    );
  }
}

function* identitiesAllActions(cases: Item[]): Plan {
  const wire = responses(
    betaBody(),
    cases,
    live(
      signal("North pier", "text", 8),
      signal("09:35", "text", cases.length - 1),
    ),
  );
  // Sources checked 2026-12-18 · resp.multi
  // https://developers.openai.com/api/docs/guides/responses-multi-agent
  yield* together(
    "all-actions",
    cap,
    wire,
    "The six action names and item shapes follow the beta guide. Action results and encrypted strings are synthetic.",
  );
  const n = outputMessage(["Common text", " for north."], "msg_north", {
    phase: "commentary",
    agent: child,
  });
  const s = outputMessage(["Common text", " for south."], "msg_south", {
    phase: "commentary",
    agent: sibling,
  });
  const forks = [
    ...spawn("a", rootAgent, "north"),
    ...spawn("b", rootAgent, "south"),
  ];
  const separate = owned(
    responses(
      betaBody(),
      [...forks, n, s, rootAnswer],
      live(
        { ...signal("Common text", "text", 5), agent: sibling.agent_name },
        { ...signal("for north", "text", 4), agent: child.agent_name },
      ),
    ),
  );
  const sendA = itemEvents(n, 4).map((event) => ({ ...event, agent: child }));
  const sendB = itemEvents(s, 5).map((event) => ({ ...event, agent: sibling }));
  const begin = separate.events.filter((event) =>
    event.output_index === undefined
      ? event.type !== "response.completed"
      : Number(event.output_index) < 4,
  );
  const rest = separate.events.filter(
    (event) => event.output_index === 6 || event.type === "response.completed",
  );
  const events = numbered([
    ...begin,
    ...sendA.slice(0, 3),
    ...sendB,
    ...sendA.slice(3),
    ...rest,
  ]);
  // Sources checked 2026-12-18 · resp.multi
  // https://developers.openai.com/api/docs/guides/responses-multi-agent
  yield* variants(
    "responses/multi/interleaved",
    cap,
    ["sse", "ws"] as const,
    (mode) => responsesTarget(astra, mode),
    (mode) => nativeGeneration(mode, betaAPI(mode), { ...separate, events }),
  );
  const late = mailbox("late", sibling, child);
  const delayed = responses(betaBody(), cases, wire.gate, {
    complete: {
      output: [...cases.map((record) => record.full), late.full],
    },
  });
  // Sources checked 2026-12-18 · resp.multi
  // https://developers.openai.com/api/docs/guides/responses-multi-agent
  yield* together(
    "terminal-only-record",
    cap,
    delayed,
    "The completed response contains one extra hosted message. No item events announced it.",
  );
  const history = [
    ...prompt,
    ...cases.map((value) => value.full),
    late.full,
    user("Use only the north pier."),
  ];
  // Sources checked 2026-12-18 · resp.multi
  // https://developers.openai.com/api/docs/guides/responses-multi-agent
  yield* together(
    "whole-tree",
    cap,
    responses(
      input(history, { multi_agent: enabled, tools: [timeTool], ...stateless }),
      [
        outputMessage(["North only", " at 09:35."], "msg_replayed", {
          phase: "final_answer",
          agent: rootAgent,
        }),
      ],
      live("North only", "09:35"),
    ),
  );
}

function* handoff(): Plan {
  const outward = functionItem(
    "fc_sub_n",
    "call_sub_n",
    timeTool.name,
    ['{"port":"nor', 'th"}'],
    { agent: child },
  );
  const returning = functionItem(
    "fc_sub_s",
    "call_sub_s",
    timeTool.name,
    ['{"port":"sou', 'th"}'],
    {
      agent: sibling,
    },
  );
  const items = [
    ...spawn("out", rootAgent, "north"),
    ...spawn("back", rootAgent, "south"),
    outward,
    returning,
  ];
  const gate = live(
    signal("nor", "arguments", 4),
    signal("sou", "arguments", 5),
  );
  const intro = owned(
    responses(betaBody({ store: true }), items, gate, { id: "resp_two_calls" }),
  );
  const replies = [result("sub_s", "18:10"), result("sub_n", "09:35")];
  const delivered = [
    mailbox("south", sibling, rootAgent),
    mailbox("north", child, rootAgent),
    rootAnswer,
  ];
  const next = owned(
    responses(
      input(replies, {
        previous_response_id: "resp_two_calls",
        multi_agent: enabled,
        tools: [timeTool],
        store: true,
      }),
      delivered,
      live("North", "09:35"),
      {
        id: "resp_together",
        created: 1_798_000_145,
        completed: 1_798_000_146,
        common: { previous_response_id: "resp_two_calls" },
      },
    ),
  );
  // Sources checked 2026-12-18 · resp.multi
  // https://developers.openai.com/api/docs/guides/responses-multi-agent
  yield* variants(
    "responses/multi/function-parents",
    cap,
    both,
    http,
    (mode) => [
      nativeGeneration(mode, betaAPI(mode), intro),
      nativeGeneration(mode, betaAPI(mode), next),
    ],
  );
  const records = [
    ...prompt,
    ...items.map((v) => v.full),
    { ...replies[0], agent: sibling },
    { ...replies[1], agent: child },
  ];
  // Sources checked 2026-12-18 · resp.multi
  // https://developers.openai.com/api/docs/guides/responses-multi-agent
  yield* together(
    "attributed-outputs",
    cap,
    responses(
      input(records, {
        ...stateless,
        multi_agent: enabled,
        tools: [timeTool],
      }),
      delivered,
      live("North", "09:35"),
    ),
  );
}

function* constraints(): Plan {
  for (const [key, context] of Object.entries({
    implicit: {},
    explicit: { context_management: automatic },
  })) {
    const childCompact = {
      ...compacted,
      id: "cmp_child",
      encrypted_content: "gAAAAABfY2hpbGRfb25seQ==",
    };
    const wire = responses(
      input([developer(longText), ...prompt], {
        multi_agent: enabled,
        ...context,
      }),
      [
        ...spawn("n", rootAgent, "north"),
        attributed(compactItem(true), rootAgent),
        attributed(compactItem(true, childCompact), child),
        mailbox("finished", child, rootAgent),
        rootAnswer,
      ],
      live("North", "09:35"),
    );
    // Sources checked 2026-12-18 · resp.multi.limits
    // https://developers.openai.com/api/docs/guides/responses-multi-agent
    yield* together("compaction-" + key, restrictions, wire);
  }
  const bad: Record<string, Obj> = {
    max_tool_calls: { max_tool_calls: 1 },
    summary: { reasoning: { summary: "auto" } },
    async: { tools: [{ ...timeTool, async: true }], parallel_tool_calls: true },
    video: {
      input: videoSource("server").history,
      tools: videoSource("server").tools,
    },
  };
  for (const [name, more] of Object.entries(bad)) {
    for (const mode of responseModes)
      // Sources checked 2026-12-18 · resp.multi.limits
      // https://developers.openai.com/api/docs/guides/responses-multi-agent
      yield* rejected(
        "responses/multi/reject-" + name,
        restrictions,
        betaAPI(mode),
        betaBody(more),
        {
          param: Object.keys(more)[0],
          message: "Incompatible with multi-agent mode.",
        },
        { modes: [mode] },
      );
  }
  const prior = { model: astra, previous_response_id: "resp_existing_multi" };
  // Sources checked 2026-12-18 · resp.multi.limits
  // https://developers.openai.com/api/docs/guides/responses-multi-agent
  yield single(
    "responses/multi/reject-standalone",
    restrictions,
    http,
    same(
      request("/v1/responses/compact?beta=true", prior, {
        headers: betaHeaders,
      }),
      openaiError(
        "json",
        "Standalone compaction is unavailable for this thread.",
        "previous_response_id",
      ),
    ),
  );
  // Sources checked 2026-12-18 · resp.multi
  // https://developers.openai.com/api/docs/guides/responses-multi-agent
  yield single(
    "responses/multi/count-replay",
    cap,
    http,
    same(
      request(
        "/v1/responses/input_tokens?beta=true",
        input(
          [
            ...prompt,
            ...spawn("first", rootAgent, "north").map((record) => record.full),
            mailbox("r", child, rootAgent).full,
          ],
          { tools: [timeTool] },
        ),
        { headers: betaHeaders },
      ),
      json({ object: "response.input_tokens", input_tokens: 909 }),
    ),
  );
}

export function* multiAgent(): Plan {
  yield* identities();
  yield* handoff();
  yield* constraints();
}
