import {
  json,
  live,
  named,
  request,
  signal,
  stream,
  type Obj,
  type Reply,
} from "../contract";
import {
  type Plan,
  dialogue,
  nativeGeneration,
  responsesTarget,
  same,
  single,
} from "../examples";
import { openaiError } from "../fixtures/errors";
import {
  astra,
  functionItem,
  numbered,
  outputMessage,
  respond,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import {
  ask,
  developer,
  exampleParts,
  follow,
  format,
  input,
  instruction,
  invalid,
  lookup,
  result,
  sequence,
  simple,
  text,
  timeTool,
  user,
  withoutConversation,
} from "./common";
import { picture, recording, toolMedia } from "./media";
import { encrypted, stateless } from "./reasoning";

const root = "/v1/responses";
export const http = responsesTarget(astra, "json");
const retrieve = (id: string, suffix = "") =>
  request(root + "/" + id + suffix, undefined, { method: "GET" });
const count = (body: Obj) => request(root + "/input_tokens", body);
const counted = (input_tokens: number) =>
  json({ object: "response.input_tokens", input_tokens });
const paragraph = ["Departure", " 09:35."];

function* stored(): Plan {
  const first = respond(
    ask({ store: true, instructions: instruction }),
    paragraph,
    {
      id: "resp_one",
      common: { previous_response_id: null },
    },
    "msg_one",
  );
  const second = respond(
    input([user(follow)], { previous_response_id: "resp_one", store: true }),
    ["Return", " 18:10."],
    {
      id: "resp_two",
      common: { previous_response_id: "resp_one", instructions: null },
    },
    "msg_two",
  );
  const third = respond(
    input([user("Round both times.")], {
      store: true,
      previous_response_id: "resp_two",
      instructions: "This time answer as a table.",
    }),
    ["10:00", " / 18:00"],
    { id: "resp_three", common: { previous_response_id: "resp_two" } },
    "msg_three",
  );
  // Sources checked 2026-12-18 · resp.state
  // https://developers.openai.com/api/docs/guides/conversation-state
  yield* sequence("state/chain", "resp.state", [first, second, third]);
  const reset = respond(
    ask({ previous_response_id: null, instructions: null, store: true }),
    ["New", " request."],
    { id: "resp_independent", common: { previous_response_id: null } },
    "msg_reset",
  );
  // Sources checked 2026-12-18 · resp.state
  // https://developers.openai.com/api/docs/guides/conversation-state
  yield* sequence("state/null-parent", "resp.state", [first, reset]);
  // Sources checked 2026-12-18 · resp.state
  // https://developers.openai.com/api/docs/guides/conversation-state
  yield* simple(
    "state/nullable-conversation",
    "resp.state",
    ask({ conversation: null }),
    {
      common: { conversation: null },
    },
  );
  const id = "conv_pier_week";
  const key = { id };
  const string = respond(
    ask({ conversation: id }),
    exampleParts,
    { id: "resp_conv_1", common: { conversation: key } },
    "msg_conv_1",
  );
  const object = respond(
    input([user(follow)], { conversation: key }),
    ["East", " 18:10."],
    { id: "resp_conv_2", common: { conversation: key } },
    "msg_conv_2",
  );
  // Sources checked 2026-12-18 · resp.state
  // https://developers.openai.com/api/docs/guides/conversation-state
  for (const spec of sequence("state/conversation", "resp.state", [
    string,
    object,
  ]))
    yield withoutConversation(spec);
  // Sources checked 2026-12-18 · resp.state
  // https://developers.openai.com/api/docs/guides/conversation-state
  yield* invalid(
    "state/conflict",
    "resp.state",
    ask({ previous_response_id: "resp_one", conversation: id }),
    "conversation",
    "An input cannot have both a parent response and a conversation.",
  );
}

function* counting(): Plan {
  const parts = [
    developer([text(instruction)]),
    user([text("Compare these."), picture, recording]),
    encrypted,
    lookup("count"),
    result("count", toolMedia),
  ];
  const controls = {
    instructions: "Return JSON.",
    access_programs: { cyber: "standard" },
    tools: [timeTool],
    parallel_tool_calls: false,
    tool_choice: "auto",
    reasoning: { effort: "medium", summary: "auto" },
    truncation: "disabled",
    text: { format, verbosity: "low" },
  };
  for (const personality of ["friendly", "pragmatic"]) {
    const body = input(parts, { ...controls, personality });
    // Sources checked 2026-12-18 · resp.count
    // https://developers.openai.com/api/reference/resources/responses/subresources/input_tokens/methods/count
    yield single(
      "responses/count/" + personality,
      "resp.count",
      http,
      same(count(body), counted(4873)),
    );
  }
  for (const [tag, other, number] of [
    ["minimal", {}, 13],
    ["conversation", { conversation: "conv_A" }, 125],
    ["conversation-object", { conversation: { id: "conv_A" } }, 125],
    [
      "previous",
      { previous_response_id: "resp_earlier", truncation: "auto" },
      310,
    ],
    [
      "nullable",
      {
        instructions: null,
        conversation: null,
        tools: null,
        reasoning: null,
        text: null,
      },
      13,
    ],
  ] as const)
    // Sources checked 2026-12-18 · resp.count
    // https://developers.openai.com/api/reference/resources/responses/subresources/input_tokens/methods/count
    yield single(
      "responses/count/" + tag,
      "resp.count",
      http,
      same(count(ask(other)), counted(number)),
    );
  for (const [key, value] of Object.entries({
    personality: "s".repeat(65),
    max_output_tokens: 128,
  })) {
    // Sources checked 2026-12-18 · resp.count
    // https://developers.openai.com/api/reference/resources/responses/subresources/input_tokens/methods/count
    yield single(
      "responses/count/invalid-" + key,
      "resp.count",
      http,
      same(
        count(ask({ [key]: value })),
        openaiError("json", "Invalid count field.", key),
      ),
    );
  }
  // Sources checked 2026-12-18 · resp.count
  // https://developers.openai.com/api/reference/resources/responses/subresources/input_tokens/methods/count
  yield single(
    "responses/count/invalid",
    "resp.count",
    http,
    same(
      count(
        ask({ conversation: "conv_A", previous_response_id: "resp_earlier" }),
      ),
      openaiError(
        "json",
        "Choose one source of history.",
        "previous_response_id",
      ),
    ),
  );
}

const notFound = openaiError(
  "json",
  "Response not found.",
  "response_id",
  "response_not_found",
  404,
);
const deleted = (id: string) =>
  json({ object: "response.deleted", id, deleted: true });
const page = (data: Obj[], has_more: boolean) =>
  json({
    object: "list",
    data,
    first_id: data[0].id,
    last_id: data.at(-1)!.id,
    has_more,
  });
export const includeQuery =
  "include%5B%5D=reasoning.encrypted_content&include%5B%5D=message.input_image.image_url";

function* storage(): Plan {
  const id = "resp_nav";
  const messages = [
    {
      type: "message",
      id: "msg_order_0",
      role: "developer",
      status: "completed",
      content: [text(instruction)],
    },
    {
      type: "message",
      id: "msg_order_1",
      role: "user",
      status: "completed",
      content: [text("Compare."), picture],
    },
    encrypted,
    outputMessage(["First comparison."], "msg_order_3").full,
    {
      type: "message",
      id: "msg_order_4",
      role: "user",
      status: "completed",
      content: [text("Use the first time.")],
    },
  ];
  const body = input(
    [
      developer([text(instruction)]),
      user([text("Compare."), picture]),
      encrypted,
      messages[3],
      user("Use the first time."),
    ],
    { store: true },
  );
  const create = respond(body, paragraph, { id });
  const remove = request(root + "/" + id, undefined, { method: "DELETE" });
  // Sources checked 2026-12-18 · resp.storage resp.include
  // https://developers.openai.com/api/reference/resources/responses/methods/retrieve
  // https://developers.openai.com/api/reference/resources/responses/subresources/input_items/methods/list
  // https://developers.openai.com/api/reference/resources/responses/methods/delete
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield dialogue(
    "responses/storage/cursor",
    "resp.storage resp.include",
    "json",
    http,
    [
      nativeGeneration("json", responsesAPI, create),
      same(retrieve(id, "?stream=false&" + includeQuery), json(create.result)),
      same(
        retrieve(id, "/input_items?order=asc&limit=1&" + includeQuery),
        page([messages[0]], true),
      ),
      same(
        retrieve(
          id,
          "/input_items?order=asc&limit=100&after=msg_order_0&" + includeQuery,
        ),
        page(messages.slice(1), false),
      ),
      same(
        retrieve(id, "/input_items?order=desc&limit=2&" + includeQuery),
        page([messages[4], messages[3]], true),
      ),
      same(
        retrieve(
          id,
          "/input_items?order=desc&limit=2&after=msg_order_3&" + includeQuery,
        ),
        page([messages[2], messages[1]], true),
      ),
      same(
        retrieve(id, "/input_items?after=msg_order_1"),
        page([messages[0]], false),
      ),
      same(remove, deleted(id)),
      same(retrieve(id), notFound),
      same(retrieve(id, "/input_items"), notFound),
      same(remove, notFound),
    ],
  );
  for (const limit of [0, 101])
    // Sources checked 2026-12-18 · resp.storage
    // https://developers.openai.com/api/reference/resources/responses/methods/retrieve
    // https://developers.openai.com/api/reference/resources/responses/subresources/input_items/methods/list
    // https://developers.openai.com/api/reference/resources/responses/methods/delete
    yield single(
      "responses/storage/limit-" + limit,
      "resp.storage",
      http,
      same(
        retrieve(id, "/input_items?limit=" + limit),
        openaiError("json", "Invalid page size.", "limit"),
      ),
    );
}

const queued = (result: Obj, status = "queued") => ({
  ...result,
  status,
  usage: null,
  completed_at: null,
  output: [],
  error: null,
});
const task = (window: string, extra: Obj = {}) =>
  ask({
    background: true,
    background_options: { completion_window: window },
    service_tier: "default",
    stream: false,
    ...extra,
  });
const cancel = (id: string) => request(root + "/" + id + "/cancel");
const job = (id: string, body: Obj, created = 1_798_000_120) =>
  respond(body, paragraph, {
    id,
    created,
    completed: created + 2603,
    common: {
      background: true,
      service_tier: "default",
      ...(body.previous_response_id
        ? { previous_response_id: body.previous_response_id }
        : {}),
    },
  }).result;

function* background(): Plan {
  for (const window of ["soonest", "2h", "8h"]) {
    for (const store of [true, false]) {
      const body = task(window, {
        store,
        service_tier: store ? "default" : "auto",
      });
      const id = "resp_scheduled";
      const complete = job(id, body);
      // Sources checked 2026-12-18 · resp.background
      // https://developers.openai.com/api/docs/guides/background
      yield dialogue(
        "responses/background/" + window + "-" + store,
        "resp.background",
        "json",
        http,
        [
          same(request(root, body), json(queued(complete))),
          same(retrieve(id), json(queued(complete, "in_progress"))),
          same(retrieve(id), json(complete)),
        ],
      );
    }
    const id = "resp_cancel";
    const body = task(window);
    const pending = queued(job(id, body));
    const result = { ...pending, status: "cancelled" };
    // Sources checked 2026-12-18 · resp.background
    // https://developers.openai.com/api/docs/guides/background
    yield dialogue(
      "responses/background/cancel-" + window,
      "resp.background",
      "json",
      http,
      [
        same(request(root, body), json(pending)),
        same(cancel(id), json(result)),
        same(cancel(id), json(result)),
        same(retrieve(id), json(result)),
      ],
    );
  }
  for (const [tag, settings] of Object.entries({
    sync: task("2h", { background: false }),
    wrong: task("1h"),
    tier: task("8h", { service_tier: "priority" }),
    fast: task("2h", { service_tier: "fast" }),
  }))
    // Sources checked 2026-12-18 · resp.background
    // https://developers.openai.com/api/docs/guides/background
    yield single(
      "responses/background/invalid-" + tag,
      "resp.background",
      http,
      same(
        request(root, settings),
        openaiError(
          "json",
          "Invalid discounted completion window.",
          "background_options.completion_window",
        ),
      ),
    );
  // Sources checked 2026-12-18 · resp.background
  // https://developers.openai.com/api/docs/guides/background
  yield single(
    "responses/background/cancel-sync",
    "resp.background",
    http,
    same(
      cancel("resp_sync"),
      openaiError(
        "json",
        "Only background responses can be cancelled.",
        "response_id",
      ),
    ),
  );
  yield* backgroundDefaults();
}

function* backgroundDefaults(): Plan {
  const implicit = ask({ background: true });
  const done = job("resp_completed", implicit);
  // Sources checked 2026-12-18 · resp.background
  // https://developers.openai.com/api/docs/guides/background
  yield dialogue(
    "responses/background/defaults",
    "resp.background",
    "json",
    http,
    [
      same(request(root, implicit), json(queued(done))),
      same(retrieve("resp_completed"), json(done)),
      same(cancel("resp_completed"), json(done)),
      same(cancel("resp_completed"), json(done)),
    ],
  );
  for (const model of [
    "gpt-6.2-astra",
    "gpt-6.2-sol",
    "gpt-6.1-terra",
    "gpt-6-luna",
  ]) {
    const payload = { ...task("2h"), model };
    const reply = job("resp_two_hours", payload);
    // Sources checked 2026-12-18 · resp.background
    // https://developers.openai.com/api/docs/guides/background
    yield single(
      "responses/background/discount-" + model,
      "resp.background",
      responsesTarget(model, "json"),
      same(request(root, payload), json(queued(reply))),
    );
  }
  const firstId = "resp_scheduled_tool";
  const options = {
    background: true,
    background_options: {
      completion_window: "8h",
      continuation_id: "job-a-6729",
    },
    tools: [timeTool],
    service_tier: "default",
    ...stateless,
  };
  const initial = input([user()], options);
  const call = functionItem("fc_background", "call_background", "departure", [
    '{"port":"nor',
    'th"}',
  ]);
  const answer = responses(
    initial,
    [{ added: encrypted, full: encrypted, inner: [] }, call],
    live(signal("nor", "arguments"), signal("th", "arguments")),
    { id: firstId, common: { background: true, service_tier: "default" } },
  ).result;
  for (const expired of [false, true]) {
    const history = expired ? [user(), encrypted, call.full] : [];
    const next = input([...history, result("background")], {
      ...options,
      ...(expired ? {} : { previous_response_id: firstId }),
    });
    const id = "resp_job_finish";
    const finish = job(id, next, expired ? 1_801_000_130 : 1_798_000_130);
    // Sources checked 2026-12-18 · resp.background
    // https://developers.openai.com/api/docs/guides/background
    yield dialogue(
      "responses/background/continuation-" + (expired ? "replay" : "available"),
      "resp.background",
      "json",
      http,
      [
        same(request(root, initial), json(queued(answer))),
        same(retrieve(firstId), json(answer)),
        ...(expired ? [same(retrieve(firstId), notFound)] : []),
        same(request(root, next), json(queued(finish))),
        same(retrieve(id), json(finish)),
      ],
      "The continuation ID selects the scheduling group. The parent or full input provides the context.",
    );
  }
}

function* resume(): Plan {
  const id = "resp_resume";
  const body = ask({
    background: true,
    background_options: { completion_window: "soonest" },
    stream: true,
    store: true,
  });
  const wire = responses(
    body,
    [outputMessage(["Prefix", " visible.", " Resume", " here."], "msg_resume")],
    live("Prefix", "visible"),
    { id, common: { background: true } },
  );
  const pending = queued(wire.result);
  const events = numbered([
    { type: "response.created", response: pending },
    { type: "response.queued", response: pending },
    ...wire.events.slice(1),
  ]);
  const boundary = events.findIndex((e: Obj) => e.delta === " visible.");
  const keepalive = { type: "keepalive", sequence_number: 90021 };
  const head = [...events.slice(0, boundary + 1), keepalive];
  const tail = events.slice(boundary + 1);
  const reconnect = retrieve(
    id,
    "?stream=true&starting_after=6&include_obfuscation=false&" + includeQuery,
  );
  // Sources checked 2026-12-18 · resp.background.resume resp.stream.lifecycle live.failure
  // https://developers.openai.com/api/docs/guides/background
  // https://developers.openai.com/api/reference/resources/responses/methods/retrieve
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield dialogue(
    "responses/background/resume",
    "resp.background.resume resp.stream.lifecycle live.failure",
    "sse",
    http,
    [
      same(
        request(root, body),
        stream("sse", head.map(named), { disconnect: true }),
        live("Prefix", "visible"),
      ),
      same(reconnect, stream("sse", tail.map(named)), live("Resume", "here.")),
    ],
    "Stored event 6 is the second text delta. The keepalive counter is connection-local.",
  );
  // Sources checked 2026-12-18 · resp.background.resume
  // https://developers.openai.com/api/docs/guides/background
  // https://developers.openai.com/api/reference/resources/responses/methods/retrieve
  yield dialogue(
    "responses/background/cursor-zero",
    "resp.background.resume",
    "sse",
    http,
    [
      same(
        retrieve(id, "?stream=true&starting_after=0"),
        stream("sse", events.slice(1).map(named)),
        live("Prefix", "here."),
      ),
    ],
  );
  const bad = (
    name: string,
    client: ReturnType<typeof request>,
    reply: Reply,
  ) =>
    dialogue(
      "responses/background/" + name,
      "resp.background.resume",
      "sse",
      http,
      [same(client, reply, { control: "rejected" })],
    );
  for (const window of ["2h", "8h"])
    // Sources checked 2026-12-18 · resp.background.resume
    // https://developers.openai.com/api/docs/guides/background
    // https://developers.openai.com/api/reference/resources/responses/methods/retrieve
    yield bad(
      "stream-" + window,
      request(root, task(window, { stream: true })),
      openaiError("sse", "Discounted windows cannot stream.", "stream"),
    );
  // Sources checked 2026-12-18 · resp.background.resume
  // https://developers.openai.com/api/docs/guides/background
  // https://developers.openai.com/api/reference/resources/responses/methods/retrieve
  yield bad(
    "originally-nonstream",
    retrieve("resp_json", "?stream=true"),
    openaiError("sse", "Streaming was disabled at creation.", "stream"),
  );
}

export function* responseState(): Plan {
  yield* stored();
  yield* counting();
  yield* storage();
  yield* background();
  yield* resume();
}
