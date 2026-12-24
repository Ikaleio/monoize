import { both, live, signal, type Obj } from "../contract";
import {
  type Plan,
  nativeGeneration,
  responsesTarget,
  variants,
} from "../examples";
import { rejected } from "../fixtures/failure";
import {
  astra,
  functionItem,
  item,
  outputMessage,
  reasoningItem,
  respond,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import {
  ask,
  developer,
  follow,
  input,
  instruction,
  invalid,
  model62,
  result,
  sample,
  sequence,
  timeTool,
  user,
  withoutConversation,
} from "./common";
import { cipher, reasoningUsage, stateless, update } from "./reasoning";

export const clock = { type: "clock" };
export const persistent = { experimental: { persistent: { deadline: "24h" } } };
export const clockSettings = { reasoning: persistent, tools: [clock] };
export const firstCutoff = "2026-12-08T14:00:00Z";
const start = "2026-12-07T14:00:00Z";
const original = Date.parse(start) / 1000;
const constraints = {
  reasoning: persistent,
  instructions: instruction,
  tools: [clock, timeTool],
};
const inline = { ...stateless, ...constraints };
const root = [developer("Use the original time zone."), user()];
const created = "resp_activated";
const renew = update({ reasoning: persistent });
export const deadline = (
  id: string,
  reason: "activated" | "updated" | "turn_start",
  cutoff = firstCutoff,
) => ({
  type: "reasoning_deadline",
  id: "rd_" + id,
  deadline: cutoff,
  reason,
});
export const reminder = (id: string, current_time: string) => ({
  type: "current_time_reminder",
  id: "ctr_" + id,
  current_time,
});
export function checkedAt(id: string, when: string) {
  const call_id = "call_clock_" + id;
  return [
    { type: "clock_call", id: "cc_" + id, call_id },
    { type: "clock_call_output", id: "cco_" + id, call_id, output: when },
  ];
}
const timing = [
  deadline("one", "activated"),
  reminder("one", start),
  ...checkedAt("one", "2026-12-07T14:20:00Z"),
];
const words = ["North pier", " at 09:35."];
const answer = outputMessage(words, "msg_clock_done", {
  phase: "final_answer",
});
const gate = live("North pier", "09:35");
const thought = reasoningItem("rs_clock", [], {
  encrypted_content: cipher,
  status: "completed",
});
const preamble = outputMessage(
  ["Reading", " the timetable."],
  "msg_clock_pre",
  { phase: "commentary" },
);
const call = functionItem("fc_depart", "call_depart", "departure", [
  '{"port":"nor',
  'th"}',
]);
const returned = result("depart");
const initialItems = [...timing.map((v) => item(v)), thought, preamble, call];
const saved = [
  ...root,
  ...timing,
  {
    type: "reasoning",
    id: "rs_clock",
    summary: [],
    encrypted_content: cipher,
    status: "completed",
  },
  {
    type: "message",
    role: "assistant",
    phase: "commentary",
    id: "msg_clock_pre",
    status: "completed",
    content: [
      { type: "output_text", text: "Reading the timetable.", annotations: [] },
    ],
  },
  {
    type: "function_call",
    id: "fc_depart",
    call_id: "call_depart",
    status: "completed",
    name: "departure",
    arguments: '{"port":"north"}',
  },
  returned,
];

function initial(store: boolean) {
  return responses(
    input(root, store ? { ...constraints, store } : inline),
    initialItems,
    live(signal("Reading", "text", 5), signal("nor", "arguments", 6)),
    {
      id: created,
      created: original,
      completed: original + 1220.25,
      common: { reasoning: persistent },
      usage: reasoningUsage,
    },
  );
}

function continuation(store: boolean, withUpdate = false) {
  const body = input(withUpdate ? [returned, renew] : [returned], {
    ...(store ? { ...constraints, store } : inline),
    previous_response_id: created,
  });
  const time = withUpdate ? "2026-12-07T14:30:00Z" : "2026-12-07T14:25:00Z";
  const marks = withUpdate
    ? [item(deadline("again", "updated", "2026-12-08T14:30:00Z"))]
    : [];
  return responses(
    body,
    [...marks, item(reminder("reply", time)), answer],
    gate,
    {
      id: "resp_clock_done",
      created: Date.parse(time) / 1000,
      completed: Date.parse(time) / 1000 + 25,
      common: { reasoning: persistent, previous_response_id: created },
    },
  );
}

function* activation(): Plan {
  for (const nullable of [false, true]) {
    const reasoning = nullable ? { ...persistent, effort: null } : persistent;
    const wire = responses(
      ask({ tools: [clock], reasoning }),
      [...timing.map((v) => item(v)), answer],
      gate,
      {
        created: original,
        completed: original + 1220,
        common: { reasoning },
        usage: reasoningUsage,
      },
    );
    // Sources checked 2026-12-18 · resp.persistent.start
    // https://developers.openai.com/api/docs/guides/persistent-reasoning
    yield* sample(
      "persistent/" + (nullable ? "null" : "omitted"),
      "resp.persistent.start",
      wire,
    );
  }
  // Sources checked 2026-12-18 · resp.persistent.start
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* sample(
    "persistent/tool-request",
    "resp.persistent.start",
    initial(false),
  );
  // Sources checked 2026-12-18 · resp.persistent.replay
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* sample(
    "persistent/stateless-result",
    "resp.persistent.replay",
    responses(
      input(saved, inline),
      [
        item(reminder("two", "2026-12-07T14:27:00Z")),
        ...checkedAt("two", "2026-12-07T14:28:00Z").map((v) => item(v)),
        answer,
      ],
      gate,
      {
        created: original + 1620,
        completed: original + 1710,
        common: { reasoning: persistent },
      },
    ),
  );
  // Sources checked 2026-12-18 · resp.persistent.replay resp.persistent.renew
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* sequence(
    "persistent/stored",
    "resp.persistent.replay resp.persistent.renew",
    [initial(true), continuation(true)],
    "A tool result alone keeps the cutoff. The provider emits no new deadline item.",
  );
  // Sources checked 2026-12-18 · resp.persistent.renew
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* sequence("persistent/explicit-renewal", "resp.persistent.renew", [
    initial(true),
    continuation(true, true),
  ]);
  // Sources checked 2026-12-18 · resp.persistent.replay
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* variants(
    "responses/persistent/socket-memory",
    "resp.persistent.replay",
    ["ws"] as const,
    responsesTarget(astra, "ws", { continuation: true }),
    (mode) =>
      [initial(false), continuation(false)].map((g) =>
        nativeGeneration(mode, responsesAPI, g),
      ),
  );
  yield* activationRespTrip();
}

function* activationRespTrip(): Plan {
  const next = responses(
    input([user(follow)], {
      ...constraints,
      store: true,
      previous_response_id: "resp_clock_done",
    }),
    [
      item(deadline("fresh", "turn_start", "2026-12-08T16:00:00Z")),
      item(reminder("three", "2026-12-07T16:00:00Z")),
      outputMessage(["Return pier", " at 18:10."], "msg_trip", {
        phase: "final_answer",
      }),
    ],
    live("Return", "18:10"),
    {
      id: "resp_trip",
      created: original + 7200,
      completed: original + 7340,
      common: {
        reasoning: persistent,
        previous_response_id: "resp_clock_done",
      },
    },
  );
  // Sources checked 2026-12-18 · resp.persistent.renew
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* sequence("persistent/user-after-answer", "resp.persistent.renew", [
    initial(true),
    continuation(true),
    next,
  ]);
  const changed = responses(
    input(
      [...saved, update({ reasoning: { ...persistent, effort: null } })],
      inline,
    ),
    [item(deadline("explicit", "updated", "2026-12-09T15:00:00Z")), answer],
    gate,
    {
      created: original + 90000,
      completed: original + 90120,
      common: { reasoning: persistent },
    },
  );
  // Sources checked 2026-12-18 · resp.persistent.renew
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* sample("persistent/late-renewal", "resp.persistent.renew", changed);
  // Sources checked 2026-12-18 · resp.persistent.renew
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* sample(
    "persistent/developer-update",
    "resp.persistent.renew",
    responses(
      input([...saved, developer("Show both time zones.")], inline),
      [item(reminder("extra", "2026-12-07T14:30:00Z")), answer],
      gate,
      {
        created: original + 1800,
        completed: original + 1900,
        common: { reasoning: persistent },
      },
    ),
  );
}

function* expiration(): Plan {
  const compact = {
    type: "compaction",
    id: "cmp_deadline",
    encrypted_content: "gAAAAABfcHJpb3JfY29tcGFjdA==",
  };
  const context_management = [{ type: "compaction", compact_threshold: 1000 }];
  const retained = [
    item(compact),
    item(deadline("continued", "activated")),
    item(reminder("continued", "2026-12-08T13:59:10Z")),
    answer,
  ];
  // Sources checked 2026-12-18 · resp.persistent.compact
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* sample(
    "persistent/repeat-cutoff",
    "resp.persistent.compact",
    responses(
      input(
        [...saved, developer("Examples from the old chart. ".repeat(500))],
        { ...inline, context_management },
      ),
      retained,
      gate,
      {
        created: original + 86200,
        completed: original + 86399,
        common: { reasoning: persistent },
      },
    ),
  );
  const closing = outputMessage(
    ["The last", " available sample"],
    "msg_expiring",
    {
      phase: "commentary",
      status: "incomplete",
    },
  );
  const expired = responses(
    input(saved, inline),
    [...checkedAt("last", "2026-12-08T13:59:48Z").map((v) => item(v)), closing],
    live("last", "available"),
    {
      created: original + 86380,
      status: "incomplete",
      incomplete: "reasoning_deadline_exceeded",
      common: { reasoning: persistent },
      usage: reasoningUsage,
    },
  );
  // Sources checked 2026-12-18 · resp.persistent.compact resp.incomplete
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample(
    "persistent/incomplete",
    "resp.persistent.compact resp.incomplete",
    expired,
  );
  // Sources checked 2026-12-18 · resp.persistent.compact
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* sample(
    "persistent/completed-last-step",
    "resp.persistent.compact",
    responses(input(saved, inline), [answer], gate, {
      created: original + 86390,
      completed: original + 86405,
      common: { reasoning: persistent },
    }),
    responsesAPI,
    "A step that starts before the deadline may finish after it.",
  );
  // Sources checked 2026-12-18 · resp.persistent.compact
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* rejected(
    "responses/persistent/too-late",
    "resp.persistent.compact",
    responsesAPI,
    input(saved, inline),
    {
      message:
        "The deadline elapsed before this tool result. Renew the window in input.",
      param: "input",
      status: 400,
    },
    {
      note: "The fixture server receives this call at hour 25. Repeating top-level persistent settings cannot renew it.",
    },
  );
}

function* restrictions(): Plan {
  const changes: Record<string, [Obj, string]> = {
    fixed: [
      { reasoning: { ...persistent, effort: "high" } },
      "reasoning.effort",
    ],
    privateEffort: [
      { reasoning: { ...persistent, effort: "disabled" } },
      "reasoning.effort",
    ],
    short: [
      { reasoning: { experimental: { persistent: { deadline: "12h" } } } },
      "reasoning.experimental.persistent.deadline",
    ],
    noClock: [{ tools: [timeTool] }, "tools"],
    conversation: [{ conversation: "conv_clock" }, "conversation"],
    truncate: [{ truncation: "auto" }, "truncation"],
    disabled: [{ truncation: "disabled" }, "truncation"],
    update: [
      {
        input: [
          ...saved,
          update({ reasoning: { ...persistent, effort: "low" } }),
        ],
        tools: [clock, timeTool],
      },
      "input",
    ],
  };
  for (const [tag, [extra, key]] of Object.entries(changes))
    // Sources checked 2026-12-18 · resp.persistent.invalid
    // https://developers.openai.com/api/docs/guides/persistent-reasoning
    for (const spec of invalid(
      "persistent/incompatible-" + tag,
      "resp.persistent.invalid",
      ask({ ...clockSettings, ...extra }),
      key,
      "Invalid persistent reasoning combination.",
    ))
      yield tag === "conversation" ? withoutConversation(spec) : spec;
  // Sources checked 2026-12-18 · resp.persistent.invalid
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* invalid(
    "persistent/legacy-model",
    "resp.persistent.invalid",
    ask(clockSettings, model62),
    "reasoning.experimental.persistent",
    "This model does not support persistent reasoning.",
  );
  // Sources checked 2026-12-18 · resp.persistent.invalid
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* rejected(
    "responses/persistent/multi",
    "resp.persistent.invalid",
    {
      ...responsesAPI,
      path: "/v1/responses?beta=true",
      headers: { "openai-beta": "responses_multi_agent=v1" },
    },
    ask({ ...clockSettings, multi_agent: { enabled: true } }),
    {
      message: "Persistent reasoning requires a single agent.",
      param: "multi_agent",
    },
  );
  // Sources checked 2026-12-18 · resp.persistent.renew
  // https://developers.openai.com/api/docs/guides/persistent-reasoning
  yield* variants(
    "responses/persistent/http-reset",
    "resp.persistent.renew",
    both,
    responsesTarget(astra, "json"),
    (mode) => {
      const early = respond(
        ask({ reasoning: { effort: "low" }, tools: [clock], store: true }),
        words,
        {
          id: "resp_fixed",
          created: original - 60,
          completed: original - 20,
        },
      );
      const body = input([renew, user(follow)], {
        reasoning: { effort: "low" },
        tools: [clock],
        previous_response_id: "resp_fixed",
        store: true,
      });
      const later = responses(
        body,
        [
          item(deadline("change", "activated")),
          item(reminder("new", start)),
          answer,
        ],
        gate,
        {
          created: original,
          completed: original + 27,
          common: {
            previous_response_id: "resp_fixed",
            reasoning: { effort: "low" },
          },
        },
      );
      return [early, later].map((turn) =>
        nativeGeneration(mode, responsesAPI, turn),
      );
    },
    "Compatibility probe. Each reasoning object obeys mutual exclusion. The guide does not confirm transitions from fixed effort.",
  );
}

export function* persistentCases(): Plan {
  yield* activation();
  yield* expiration();
  yield* restrictions();
}
