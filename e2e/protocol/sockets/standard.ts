import {
  check,
  close,
  closed,
  inspect,
  json,
  listenFor,
  live,
  offer,
  ping,
  push,
  quiet,
  request,
  send,
  signal,
  stream,
  ws,
  type Obj,
} from "../contract";
import { type Plan, nativeGeneration, same } from "../examples";
import { openaiError } from "../fixtures/errors";
import {
  functionItem,
  item,
  outputMessage,
  respond,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import { exchange } from "../output";
import {
  ask,
  developer,
  follow,
  input,
  instruction,
  jsonPieces,
  result,
  text,
  timeTool,
  timed,
  user,
} from "../responses/common";
import {
  automatic,
  compactItem,
  compactPath,
  compacted,
  extraTools,
  longContext,
  merged,
  summaryObject,
  trigger,
} from "../responses/compaction";
import { picture } from "../responses/media";
import {
  encrypted,
  high,
  requestSettings,
  stateless,
  useSchema,
} from "../responses/reasoning";
import {
  type Channel,
  chain,
  continuation,
  create,
  failure,
  held,
  main,
  make,
  miss,
  problem,
  socketCase,
  socketPair,
  standard,
  turn,
} from "./common";

const defaultLane = "ws.standard.default";
const latest = "ws.standard.latest";
const again = { socket: "second" };
const context = [developer(), user()];
const settings = { ...stateless, instructions: instruction, tools: [timeTool] };
const functionCall = functionItem("fc_local", "call_local", timeTool.name, [
  '{"port":"nor',
  'th"}',
]);
const parent = responses(
  input(context, settings),
  [
    item(encrypted),
    outputMessage(["I will", " check."], "msg_intro", { phase: "commentary" }),
    functionCall,
  ],
  live(signal("check.", "text", 1), signal("nor", "arguments", 2)),
  { id: "resp_local" },
);

function replay(ch: Channel, explicit: boolean) {
  return make(
    "Replayed",
    ch,
    {
      ...settings,
      ...(explicit ? { previous_response_id: null } : {}),
      input: [
        ...context,
        encrypted,
        outputMessage(["I will check."], "msg_intro", { phase: "commentary" })
          .full,
        functionCall.full,
        result("local"),
      ],
    },
    2,
  );
}

function prepared(id: string, body: Obj, index: number, ch: Channel = {}) {
  return socketPair(
    timed(
      responses(
        { ...body, generate: false },
        [],
        { control: "no-output" },
        {
          id,
          usage: {
            input_tokens: 148,
            input_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
            output_tokens: 0,
            output_tokens_details: { reasoning_tokens: 0 },
            total_tokens: 148,
          },
          common: { previous_response_id: body.previous_response_id ?? null },
        },
      ),
      index,
    ),
    ch,
  );
}

function* behavior(): Plan {
  const open = make(
    "default",
    { headers: { "x-client-request-id": "client_ws_00" } },
    { input: [user("港口 🚢")] },
  );
  const second = continuation("continued", "default", {
    headers: { "x-client-request-id": "client_ws_00" },
  });
  const utf8 = Buffer.from(JSON.stringify(open.client.body));
  const part = utf8.indexOf(Buffer.from("🚢"));
  open.client.fragments = [1, part, part + 2];
  open.offered.feed!.fragment = true;
  // Sources checked 2026-12-18 · ws.standard.default ws.standard.live live.gate
  // https://developers.openai.com/api/reference/resources/responses/methods/connect
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://html.spec.whatwg.org/multipage/server-sent-events.html
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://aistudio.google.com/api-reference/generate-content
  yield socketCase(
    "default",
    defaultLane + " ws.standard.live live.gate",
    standard(),
    [
      ...exchange("create", open),
      ping("client", main),
      ping("provider", main),
      ...exchange("follow", second),
    ],
  );
  yield* behaviorLatestTool();
  for (const [name, parameters] of Object.entries({
    background: { background: true },
    stream: { stream: false },
  })) {
    // Sources checked 2026-12-18 · ws.standard.errors
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain(
      "flags/" + name,
      "ws.standard.errors",
      standard(),
      [
        failure(
          ask(parameters),
          problem("invalid_request", name, "Unsupported WebSocket parameter."),
        ),
        make("valid"),
      ],
      "A Standard server rejects this HTTP-only option. There is no transport fallback in this conversation.",
    );
  }
  const expanded = problem(
    "misalignment_policy_violation",
    null,
    "Review the sample action.",
    400,
    {
      headers: { "x-request-id": "req_ws_step" },
      misalignment: {
        detailed_explanation: "The example requires confirmation.",
        review_target: null,
        error_type: "other",
        steer: { message: "Ask for confirmation." },
      },
    },
  );
  const rate = {
    type: "error",
    status: 429,
    sequence_number: 0,
    error: {
      code: "rate_limit_exceeded",
      message: "Back off.",
      type: "rate_limit_error",
      param: null,
      headers: { "retry-after": "4", "x-ratelimit-remaining-requests": "0" },
    },
  };
  // Sources checked 2026-12-18 · ws.standard.errors
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield chain("request-errors", "ws.standard.errors", standard(), [
    failure(ask(), expanded),
    failure(ask(), rate),
    miss("lost"),
    make("new"),
  ]);
}

function* behaviorLatestTool(): Plan {
  const local = socketPair(parent);
  const next = make(
    "answer",
    {},
    {
      ...settings,
      previous_response_id: "resp_local",
      input: [result("local")],
    },
    1,
  );
  const end = continuation("other", "answer", {}, 2, {
    instructions: "Use eastbound services.",
    input: [user(follow)],
  });
  // Sources checked 2026-12-18 · ws.standard.latest ws.standard.live
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield chain("latest/tool", latest + " ws.standard.live", standard(), [
    local,
    next,
    end,
  ]);
  for (const fresh of [false, true])
    // Sources checked 2026-12-18 · ws.standard.fresh
    // https://developers.openai.com/api/docs/guides/websocket-mode
    yield chain(
      "fresh/" + (fresh ? "null" : "omitted"),
      "ws.standard.fresh",
      standard(),
      [
        make("before"),
        make("after", {}, fresh ? { previous_response_id: null } : {}, 1),
        continuation("afterReply", "after", {}, 2),
      ],
    );
  for (const more of [[], [user(follow)]]) {
    const first = prepared("resp_warm", input(context, settings), 0);
    const next = make(
      "ready",
      {},
      {
        ...settings,
        input: more,
        previous_response_id: "resp_warm",
        generate: true,
      },
      1,
    );
    // Sources checked 2026-12-18 · ws.standard.prepare
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain(
      "prepare/" + (more.length ? "suffix" : "empty"),
      "ws.standard.prepare",
      standard(),
      [first, next],
    );
  }
  const after = prepared(
    "resp_staged",
    input([user("Next trip?")], {
      ...settings,
      previous_response_id: "resp_answer",
    }),
    2,
  );
  // Sources checked 2026-12-18 · ws.standard.prepare ws.standard.latest
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield chain("prepare/middle", "ws.standard.prepare " + latest, standard(), [
    local,
    next,
    after,
    continuation("stagedAnswer", "staged", {}, 3, { ...settings, input: [] }),
  ]);
}

function* reuse(): Plan {
  const stored = make("kept", {}, { store: true });
  const later = continuation("newer", "kept", {}, 1, { store: true });
  // Sources checked 2026-12-18 · ws.standard.stored
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield chain("stored/ancestor", "ws.standard.stored", standard(), [
    stored,
    later,
    continuation("forkFromStored", "kept", {}, 2, { store: true }),
  ]);
  for (const keep of [true, false]) {
    const reconnect = keep
      ? continuation("hydrated", "kept", again, 3, { store: true })
      : miss("kept", again, { store: true });
    // Sources checked 2026-12-18 · ws.standard.stored ws.standard.reconnect
    // https://developers.openai.com/api/docs/guides/websocket-mode
    yield socketCase(
      "stored/reconnect-" + keep,
      "ws.standard.stored ws.standard.reconnect",
      standard(),
      [
        ...exchange("initial", stored),
        close("client", main),
        closed("client", main, 1000),
        ...exchange("try", reconnect),
        ...(!keep
          ? exchange("fresh", make("newData", again, { store: true }, 4))
          : []),
      ],
      "The origin can hydrate stored history only while it remains available.",
    );
  }
  for (const explicit of [true, false]) {
    // Sources checked 2026-12-18 · ws.standard.reconnect
    // https://developers.openai.com/api/docs/guides/websocket-mode
    yield socketCase(
      "reconnect/replay-" + explicit,
      "ws.standard.reconnect",
      standard(),
      [
        ...exchange("old", socketPair(parent)),
        close("client", main),
        closed("client", main, 1000),
        ...exchange(
          "missing",
          miss("local", again, { ...settings, input: [result("local")] }),
        ),
        ...exchange("replay", replay(again, explicit)),
        ...exchange(
          "latest",
          continuation("continueAgain", "Replayed", again, 3),
        ),
      ],
    );
  }
  const expired = {
    type: "error",
    status: 400,
    error: {
      code: "websocket_connection_limit_reached",
      message:
        "Responses websocket connection limit reached (60 minutes). Create a new websocket connection to continue.",
      type: "invalid_request_error",
    },
  };
  // Sources checked 2026-12-18 · ws.standard.lifetime ws.standard.errors
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase(
    "lifetime",
    "ws.standard.lifetime ws.standard.errors",
    standard(),
    [
      ...exchange("before", socketPair(parent)),
      listenFor("limit", main),
      push("limit", main),
      offer("limit", ws(expired)),
      check("limit", ws(expired), "rejected"),
      close("provider", main, 1000),
      closed("client", main, 1000),
      ...exchange("new", replay(again, true)),
    ],
    "The origin simulates the time limit with a connection-level error. The transcript does not wait an hour.",
  );
}

function* aborts(): Plan {
  const lost = create(ask({ store: false }));
  // Sources checked 2026-12-18 · ws.standard.abort
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase(
    "abort/no-events",
    "ws.standard.abort",
    standard(),
    [
      send("uncertain", lost),
      inspect("uncertain", lost),
      offer("uncertain", stream("ws", [], { disconnect: true })),
      check("uncertain", stream("ws", [], { disconnect: true }), "interrupted"),
      quiet("provider", undefined, undefined, 250),
    ],
    "The origin reads the frame and disconnects. No event confirms acceptance. Do not replay it.",
  );
  const mid = turn("interrupted");
  const visible = {
    ...mid,
    events: mid.events.slice(
      0,
      mid.events.findIndex((e) => e.type === "response.output_text.done"),
    ),
    disconnect: true,
  };
  // Sources checked 2026-12-18 · ws.standard.abort live.failure
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield socketCase(
    "abort/partial",
    "ws.standard.abort live.failure",
    standard(),
    [
      ...exchange("cut", socketPair(visible)),
      quiet("provider", undefined, undefined, 250),
      ...exchange("new", make("fresh", again, {}, 1)),
    ],
  );
  const underWay = held("running", make("cancelled"));
  // Sources checked 2026-12-18 · ws.standard.abort live.failure
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield socketCase(
    "abort/client-after-delta",
    "ws.standard.abort live.failure",
    standard(),
    [
      ...underWay.start,
      close("client", main, 1000, "Stop"),
      closed("client", main),
      closed("provider", main),
      { op: "discard", key: underWay.key, withheld: underWay.tail },
      check(underWay.key, underWay.head),
      quiet("provider", undefined, undefined, 250),
    ],
    "When a client abandons this dedicated upstream connection, stop its generation and withhold the unused tail permanently.",
  );
  const client = create(ask({ store: false }));
  // Sources checked 2026-12-18 · ws.standard.abort
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase(
    "abort/after-accept",
    "ws.standard.abort",
    standard(),
    [
      send("unseen", client),
      inspect("unseen", client),
      offer("unseen", ws()),
      close("client", main),
      closed("client", main, 1000),
      closed("provider", main),
      check("unseen", ws(), "interrupted"),
      quiet("provider"),
    ],
    "The caller cancels before a model event. The origin has no output to return.",
  );
}

function* compress(): Plan {
  yield* compressRespReduced();
  const manual = responses(
    input([...longContext, extraTools, high, useSchema, trigger], {
      ...stateless,
      ...requestSettings,
    }),
    [compactItem()],
    { control: "no-output" },
    { id: "resp_manual", common: requestSettings },
  );
  const { reapply, continueManual } = compressReapplySetup();
  // Sources checked 2026-12-18 · ws.standard.serverCompact
  // https://developers.openai.com/api/docs/guides/compaction
  yield chain("compact/trigger", "ws.standard.serverCompact", standard(), [
    socketPair(manual),
    socketPair(continueManual),
  ]);
  const { first, shots, laterTool, records, image, generated, base, original } =
    compressFirstSetup();
  const compactOptions = {
    reasoning: requestSettings.reasoning,
    tools: [timeTool],
    image,
  };
  const saved = [
    first,
    functionCall.full,
    result("local", shots),
    laterTool,
    user(follow),
    generated.full,
  ];
  const merge = request(compactPath, input(saved, compactOptions));
  const retained = [
    { ...first, id: "msg_earliest", status: "completed" },
    {
      ...compacted,
      id: "cmp_http",
      encrypted_content: "gAAAAABfY29tcGFjdF9odHRw",
    },
    generated.full,
  ];
  const completed = same(
    merge,
    json(summaryObject(retained, { image, created_at: 1_798_000_123 })),
  );
  for (const omit of [true, false]) {
    const body = input([...retained, reapply, laterTool, user("Recheck.")], {
      ...base,
      image,
      ...(omit ? {} : { previous_response_id: null }),
    });
    const final = timed(
      respond(
        body,
        jsonPieces,
        { id: "resp_recheck", common: { image, ...requestSettings } },
        "msg_recheck",
      ),
      2,
    );
    // Sources checked 2026-12-18 · ws.standard.httpCompact ws.standard.toolImages
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://developers.openai.com/api/docs/guides/prompt-caching#switching-between-websocket-and-http-with-tool-images
    yield chain(
      "compact/http-" + omit,
      "ws.standard.httpCompact ws.standard.toolImages",
      standard(),
      [
        socketPair(original),
        same(
          request(
            compactPath,
            input([...records, generated.full], compactOptions),
          ),
          openaiError(
            "json",
            "Remove configuration updates before standalone compaction.",
            "input",
          ),
        ),
        completed,
        socketPair(final),
      ],
    );
  }
  const replay = input([...records, generated.full, user("Continue.")], {
    ...base,
    image,
  });
  // Sources checked 2026-12-18 · ws.standard.toolImages
  // https://developers.openai.com/api/docs/guides/prompt-caching#switching-between-websocket-and-http-with-tool-images
  yield chain("compact/http-summary", "ws.standard.toolImages", standard(), [
    socketPair(original),
    nativeGeneration(
      "sse",
      responsesAPI,
      timed(
        respond(
          replay,
          jsonPieces,
          { id: "resp_new_format", common: { ...requestSettings, image } },
          "msg_format",
        ),
        2,
      ),
    ),
  ]);
}

function compressFirstSetup() {
  const first = {
    type: "message",
    role: "user",
    content: [text("Use the sample.")],
  };
  const shots = [picture, { ...picture, detail: "low" }];
  const laterTool = {
    ...extraTools,
    tools: [{ ...timeTool, name: "arrival" }],
  };
  const records = [
    first,
    functionCall.full,
    result("local", shots),
    high,
    useSchema,
    laterTool,
    user(follow),
  ];
  const image = { context_compression: "enabled" };
  const generated = outputMessage(jsonPieces, "msg_review", {
    phase: "final_answer",
  });
  const base = { ...requestSettings, ...stateless, tools: [timeTool] };
  const original = responses(
    input(records, { ...base, image: { context_compression: "auto" } }),
    [generated],
    live("North", "hour"),
    { id: "resp_review", common: { image, ...requestSettings } },
  );
  return { first, shots, laterTool, records, image, generated, base, original };
}

function compressReapplySetup() {
  const reapply = {
    type: "configuration_update",
    reasoning: { effort: "high" },
    text: merged.text,
  };
  const continueManual = timed(
    respond(
      input([reapply, user(follow)], {
        ...stateless,
        ...requestSettings,
        previous_response_id: "resp_manual",
        tools: [timeTool],
      }),
      jsonPieces,
      {
        id: "resp_reapplied",
        common: { ...requestSettings, previous_response_id: "resp_manual" },
      },
      "msg_continue",
    ),
    1,
  );
  return { reapply, continueManual };
}

function* compressRespReduced(): Plan {
  const settings = {
    ...stateless,
    ...requestSettings,
    context_management: automatic,
  };
  const compressed = responses(
    input(
      [...longContext, extraTools, high, useSchema, user(follow)],
      settings,
    ),
    [compactItem(), item(merged), outputMessage(jsonPieces, "msg_merged")],
    live("North", "hour"),
    { id: "resp_reduced", common: requestSettings },
  );
  const followup = timed(
    respond(
      input([user("Next departure?")], {
        ...settings,
        previous_response_id: "resp_reduced",
      }),
      ['{"place":"East",', '"hour":11}'],
      {
        id: "resp_after",
        common: { ...requestSettings, previous_response_id: "resp_reduced" },
      },
      "msg_after",
    ),
    1,
  );
  // Sources checked 2026-12-18 · ws.standard.serverCompact
  // https://developers.openai.com/api/docs/guides/compaction
  yield chain("compact/server", "ws.standard.serverCompact", standard(), [
    socketPair(compressed),
    socketPair(followup),
  ]);
}

export function* standardSocket(): Plan {
  yield* behavior();
  yield* reuse();
  yield* aborts();
  yield* compress();
}
