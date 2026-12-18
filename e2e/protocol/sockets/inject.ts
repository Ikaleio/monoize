import { close, closed, live, quiet, signal, type Obj } from "../contract";
import { type Plan, same } from "../examples";
import {
  customItem,
  functionItem,
  outputMessage,
  responses,
} from "../fixtures/responses";
import { exchange } from "../output";
import { input, result, timeTool, timed, user } from "../responses/common";
import { picture, recording } from "../responses/media";
import {
  betaBody,
  betaHeaders,
  child,
  enabled,
  mailbox,
  owned,
  rootAgent,
  sibling,
  spawn,
} from "../responses/multi";
import { interactive, notice } from "./active";
import {
  type Channel,
  chain,
  events,
  held,
  main,
  message,
  multiplex,
  problem,
  socketCase,
  socketPair,
  standard,
} from "./common";

const id = "resp_inject";
const lane = { headers: betaHeaders, lane: "workers" };
const beta = { headers: betaHeaders };
const custom = { type: "custom", name: "get_note" };
const tools = [timeTool, custom];
const functionCall = functionItem(
  "fc_worker",
  "call_north",
  timeTool.name,
  ['{"port":"nor', 'th"}'],
  {
    agent: child,
  },
);
const rawCall = customItem(
  "ctc_worker",
  "call_south",
  custom.name,
  ["south", " route"],
  { agent: sibling },
);
const posted = outputMessage(["Workers", " are active."], "msg_waiting", {
  agent: rootAgent,
  phase: "commentary",
});
const resumed = outputMessage(["Summary", " at 09:35."], "msg_answer", {
  agent: rootAgent,
  phase: "final_answer",
});
const firstOutput = result("north", "09:35");
const otherOutput = {
  type: "custom_tool_call_output",
  call_id: rawCall.full.call_id,
  output: "18:10",
};
const assigned = [
  { ...firstOutput, agent: child, output: [recording, picture] },
  {
    ...otherOutput,
    agent: sibling,
    output: [{ type: "input_audio", file_id: "file-worker" }],
  },
];

function injection(input: Obj[], response_id = id) {
  return { type: "response.inject", response_id, input };
}
const created = { type: "response.inject.created", response_id: id };
const failed = (
  input: Obj[],
  response_id = id,
  code = "response_already_completed",
) => ({
  type: "response.inject.failed",
  response_id,
  input,
  error: { code, message: "The output batch was not committed." },
});

function original(both: boolean, received: boolean) {
  const calls = [
    ...spawn("spawn_north", rootAgent, "north"),
    ...(both ? spawn("spawn_south", rootAgent, "south") : []),
    functionCall,
    ...(both ? [rawCall] : []),
  ];
  const records = received
    ? [
        mailbox("result", child, rootAgent),
        ...(both ? [mailbox("back", sibling, rootAgent)] : []),
        resumed,
      ]
    : [];
  const gate = live(
    {
      ...signal("Workers", "text", calls.length),
      agent: rootAgent.agent_name,
      item: "msg_waiting",
    },
    received
      ? { ...signal("09:35", "text"), agent: "/root", item: "msg_answer" }
      : signal("active.", "text"),
  );
  return owned(
    responses(
      betaBody({ tools, store: false }),
      [...calls, posted, ...records],
      gate,
      { id },
    ),
  );
}

function* success(): Plan {
  const cap = "ws.inject.result";
  for (const ch of [beta, lane] as Channel[]) {
    const name = ch.lane ? "named" : "default";
    const start = interactive("turn", original(false, true), ch, [
      {
        body: injection([firstOutput]),
        ack: created,
      },
    ]);
    // Sources checked 2026-12-18 · ws.inject.result
    // https://developers.openai.com/api/docs/guides/responses-multi-agent
    // https://developers.openai.com/api/reference/resources/beta/subresources/responses/websocket-events
    yield socketCase(
      "inject/commit-" + name,
      cap,
      ch.lane ? multiplex() : standard(),
      [...start.steps, quiet("provider"), ...start.finish],
      "Submit after the complete function item. The root output after injection still belongs to the active response.",
    );
  }
  for (const [tag, values] of Object.entries({
    plain: [firstOutput, otherOutput],
    assigned,
    reversed: [...assigned].reverse(),
  })) {
    const work = interactive("turn", original(true, true), lane, [
      { body: injection(values), ack: created },
    ]);
    // Sources checked 2026-12-18 · ws.inject.batch
    // https://developers.openai.com/api/reference/resources/beta/subresources/responses/websocket-events
    yield socketCase("inject/atomic-" + tag, "ws.inject.batch", multiplex(), [
      ...work.steps,
      ...work.finish,
    ]);
  }
  const pending = interactive("turn", original(true, true), lane, [
    { body: injection([otherOutput]), ack: created },
    { body: injection([firstOutput]) },
  ]);
  // Sources checked 2026-12-18 · ws.inject.result ws.inject.batch
  // https://developers.openai.com/api/docs/guides/responses-multi-agent
  // https://developers.openai.com/api/reference/resources/beta/subresources/responses/websocket-events
  yield socketCase(
    "inject/late-ack",
    cap + " ws.inject.batch",
    multiplex(),
    [
      ...pending.steps,
      ...pending.finish,
      ...notice(
        "second",
        [{ ...created, sequence_number: pending.next }],
        lane,
      ),
      quiet("provider"),
    ],
    "Keep reading after completion. One acknowledgment for two independently submitted injections is insufficient.",
  );
  const first = interactive("turn", original(false, true), lane, [
    { body: injection([firstOutput]), ack: created },
  ]);
  const competing = { ...lane, lane: "peer" };
  const wire = owned(
    responses(
      betaBody(),
      [
        outputMessage(["Separate", " answer."], "msg_peer", {
          agent: rootAgent,
          phase: "final_answer",
        }),
      ],
      live("Separate", "answer."),
      { id: "resp_other" },
    ),
  );
  const other = held("peer", socketPair(wire, competing));
  // Sources checked 2026-12-18 · ws.inject.result live.interleave
  // https://developers.openai.com/api/docs/guides/responses-multi-agent
  // https://developers.openai.com/api/reference/resources/beta/subresources/responses/websocket-events
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase("inject/two-lanes", cap + " live.interleave", multiplex(), [
    ...other.start,
    ...first.steps,
    ...other.finish,
    ...first.finish,
  ]);
}

function* failures(): Plan {
  const cap = "ws.inject.failure";
  const other = "resp_unavailable";
  const unknown = message(injection([firstOutput], other), beta);
  const refusal = {
    ...failed([firstOutput], other, "response_not_found"),
    sequence_number: 0,
  };
  // Sources checked 2026-12-18 · ws.inject.failure
  // https://developers.openai.com/api/reference/resources/beta/subresources/responses/websocket-events
  yield chain("inject/unknown", cap, standard(), [
    same(unknown, events([refusal]), { control: "rejected" }),
    socketPair(original(false, false), beta),
  ]);
  const refused = interactive("turn", original(true, false), lane, [
    { body: injection(assigned) },
  ]);
  const retry = timed(
    owned(
      responses(
        input(assigned, {
          multi_agent: enabled,
          previous_response_id: id,
          tools,
          store: false,
        }),
        [
          mailbox("result", child, rootAgent),
          mailbox("back", sibling, rootAgent),
          resumed,
        ],
        live("Summary", "09:35"),
        { id: "resp_retry", common: { previous_response_id: id } },
      ),
    ),
    1,
  );
  // Sources checked 2026-12-18 · ws.inject.failure ws.inject.batch
  // https://developers.openai.com/api/reference/resources/beta/subresources/responses/websocket-events
  yield socketCase(
    "inject/missed-before-close",
    cap + " ws.inject.batch",
    multiplex(),
    [
      ...refused.steps,
      ...refused.finish,
      ...notice(
        "failed",
        [{ ...failed(assigned), sequence_number: refused.next }],
        lane,
      ),
      ...exchange("reuse", socketPair(retry, lane)),
      quiet("provider"),
    ],
    "The client supplies the entire uncommitted batch once in a new create. No member was committed separately.",
  );
  yield* failuresRespOther(cap);
}

function* failuresRespOther(cap: string): Plan {
  const complete = original(false, false);
  const after = message(injection([firstOutput]), lane, lane.lane);
  const late = {
    ...failed([firstOutput]),
    sequence_number: complete.events.length,
  };
  const untouched = held(
    "unrelated",
    socketPair(
      timed(
        owned(
          responses(
            betaBody(),
            [
              outputMessage(["Another", " task."], "msg_other", {
                agent: rootAgent,
                phase: "final_answer",
              }),
            ],
            live("Another", "task."),
            { id: "resp_other" },
          ),
        ),
        1,
      ),
      { ...lane, lane: "unrelated" },
    ),
  );
  // Sources checked 2026-12-18 · ws.inject.failure live.interleave
  // https://developers.openai.com/api/reference/resources/beta/subresources/responses/websocket-events
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase(
    "inject/already-complete",
    cap + " live.interleave",
    multiplex(),
    [
      ...exchange("initial", socketPair(complete, lane)),
      ...untouched.start,
      ...exchange(
        "late",
        same(after, events([late], lane.lane), { control: "rejected" }),
      ),
      ...untouched.finish,
      ...exchange("new", socketPair(retryForOne(), lane)),
    ],
  );
  for (const [tag, value] of Object.entries({
    missingId: { type: "response.inject", input: [firstOutput] },
    notList: { type: "response.inject", response_id: id, input: firstOutput },
    badResult: injection([
      { type: "custom_tool_call_output", call_id: "call_south" },
    ]),
  })) {
    const invalid = message(value, beta);
    const error = problem(
      "invalid_request",
      tag === "missingId" ? "response_id" : "input",
      "Malformed injection.",
    );
    const fresh = { ...beta, socket: "new" };
    // Sources checked 2026-12-18 · ws.inject.malformed
    // https://developers.openai.com/api/docs/guides/responses-multi-agent
    yield socketCase(
      "inject/malformed-" + tag,
      "ws.inject.malformed",
      standard(),
      [
        ...exchange("before", socketPair(complete, beta)),
        ...exchange(
          "invalid",
          same(invalid, events([error]), { control: "rejected" }),
        ),
        close("provider", main, 1008),
        closed("client", main),
        quiet("provider"),
        ...exchange(
          "fresh",
          socketPair(
            timed(
              owned(
                responses(
                  betaBody(),
                  [
                    outputMessage(
                      ["New conversation", " on a fresh socket."],
                      "msg_new",
                      {
                        agent: rootAgent,
                        phase: "final_answer",
                      },
                    ),
                  ],
                  live("conversation", "fresh"),
                  { id: "resp_new" },
                ),
              ),
              2,
            ),
            fresh,
          ),
        ),
      ],
      "The schema failure produces a 400 error and a close. The guide leaves the close code unspecified.",
    );
  }
}

function retryForOne() {
  return timed(
    owned(
      responses(
        input([firstOutput, user("Summarize.")], {
          multi_agent: enabled,
          previous_response_id: id,
          tools,
          store: false,
        }),
        [mailbox("result", child, rootAgent), resumed],
        live("Summary", "09:35"),
        { id: "resp_reply", common: { previous_response_id: id } },
      ),
    ),
    2,
  );
}

export function* injections(): Plan {
  yield* success();
  yield* failures();
}
