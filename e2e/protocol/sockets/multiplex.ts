import {
  check,
  close,
  closed,
  listenFor,
  offer,
  ping,
  prefix,
  push,
  quiet,
  send,
  ws,
  type Pair,
} from "../contract";
import {
  type Plan,
  generationReply,
  generationRequest,
  responsesTarget,
} from "../examples";
import { astra, outputMessage, responsesAPI } from "../fixtures/responses";
import { exchange } from "../output";
import { ask, user } from "../responses/common";
import {
  type Channel,
  api,
  beginAtProgress,
  chain,
  continuation,
  failure,
  held,
  main,
  make,
  miss,
  multiplex,
  problem,
  socketCase,
  turn,
} from "./common";

const parallel = "ws.mux.interleave live.interleave";
const source = { lane: "work.source" };
const branch = { lane: "work.child" };
const lane = (index: number): Channel =>
  index ? { lane: "task-" + index } : {};
const target = multiplex();
const branches = multiplex(true);
const invalidLane = problem(
  "invalid_stream_id",
  "stream_id",
  "The 'stream_id' field must be a non-empty string with at most 256 characters and may only contain letters, numbers, underscores, hyphens, and periods.",
);
const exhausted = problem(
  "websocket_stream_limit_reached",
  "stream_id",
  "This WebSocket connection has reached its maximum number of distinct stream IDs (32). Reuse an existing stream_id or open a new WebSocket connection.",
);

function* syntax(): Plan {
  const all = "Ab0_.-".repeat(42) + "Az09";
  for (const [key, value] of Object.entries({
    single: "z",
    max: all,
    punctuation: ".-_",
    upper: "RUN",
    lower: "run",
  })) {
    const ch = { lane: value };
    // Sources checked 2026-12-18 · ws.mux.syntax
    // https://developers.openai.com/api/docs/guides/websocket-mode
    yield chain("lane/" + key, "ws.mux.syntax", target, [
      make("text", ch),
      continuation("more", "text", ch),
    ]);
  }
  for (const [key, stream_id] of Object.entries({
    empty: "",
    nul: "a\0b",
    newline: "a\n",
    space: "two words",
    foreign: "港口",
    slash: "A/B",
    colon: "key:1",
    long: all + "x",
    integer: 4,
    list: ["name"],
  })) {
    const bad = failure(ask({ stream_id }), invalidLane, {}, "", true);
    // Sources checked 2026-12-18 · ws.mux.syntax ws.standard.errors
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    yield chain(
      "lane/invalid-" + key,
      "ws.mux.syntax ws.standard.errors",
      target,
      [
        make("before", lane(1)),
        bad,
        continuation("continued", "before", lane(1)),
      ],
    );
  }
  const extra = { lane: "agent_33" };
  const steps = Array.from({ length: 33 }, (_, i) =>
    exchange("t" + i, make("known" + i, lane(i), {}, i)),
  ).flat();
  // Sources checked 2026-12-18 · ws.mux.names
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase(
    "lane/names",
    "ws.mux.names",
    target,
    [
      ...steps,
      ...exchange("rejected", failure(ask({ store: false }), exhausted, extra)),
      ...exchange("last", continuation("reuse32", "known32", lane(32), 34)),
      ...exchange("first", continuation("reuse1", "known1", lane(1), 35)),
      ...exchange("default", continuation("reuse0", "known0", lane(0), 36)),
      ...exchange(
        "stillRejected",
        failure(ask({ store: false }), exhausted, { lane: "another" }),
      ),
    ],
    "Finishing responses frees active slots. A distinct name remains allocated for the connection.",
  );
}

function* interleaving(): Plan {
  const namedA = { lane: "Plan" };
  const namedB = { lane: "plan" };
  const a = held("A", make("uppercase", namedA));
  const b = held("B", make("lowercase", namedB));
  const d = held("D", make("implicit"));
  // Sources checked 2026-12-18 · ws.mux.interleave live.interleave
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase("mux/three", parallel, target, [
    a.submit,
    b.submit,
    d.submit,
    a.capture,
    b.capture,
    d.capture,
    a.publish,
    d.publish,
    b.publish,
    b.witness,
    a.witness,
    d.witness,
    ping("client", main),
    ping("provider", main),
    ...d.finish,
    ...b.finish,
    ...a.finish,
    ...exchange("followA", continuation("secondUpper", "uppercase", namedA)),
    ...exchange("followB", continuation("secondLower", "lowercase", namedB)),
    ...exchange("followD", continuation("secondDefault", "implicit")),
  ]);
  const rejected = failure(
    ask({ max_output_tokens: 5 }),
    problem(
      "invalid_value",
      "max_output_tokens",
      "Provide at least 16 output tokens.",
    ),
    namedB,
  );
  // Sources checked 2026-12-18 · ws.mux.interleave live.interleave ws.standard.errors
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase("mux/error", parallel + " ws.standard.errors", target, [
    ...a.start,
    ...exchange("bad", rejected),
    ...d.start,
    ...d.finish,
    ...a.finish,
    ...exchange("replacement", make("restored", namedB, {}, 1)),
  ]);
  const warning = problem(
    "rate_limit_exceeded",
    null,
    "The connection is busy.",
    429,
    {
      headers: { "retry-after": "1" },
      type: "rate_limit_error",
    },
  );
  // Sources checked 2026-12-18 · ws.mux.interleave live.interleave ws.standard.errors
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  yield socketCase(
    "mux/connection-level",
    parallel + " ws.standard.errors",
    target,
    [
      ...a.start,
      ...b.start,
      listenFor("notice", main),
      push("notice", main),
      offer("notice", ws(warning)),
      check("notice", ws(warning), "rejected"),
      ...a.finish,
      ...b.finish,
    ],
  );
  const waiting = held("next", make("newUpper", namedA, {}, 1));
  // Sources checked 2026-12-18 · ws.mux.fifo ws.mux.interleave live.interleave
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase(
    "mux/fifo",
    "ws.mux.fifo " + parallel,
    target,
    [
      ...a.start,
      waiting.submit,
      ...b.start,
      ...b.finish,
      prefix("A", a.visible, 100),
      ...a.finish,
      waiting.capture,
      waiting.publish,
      waiting.witness,
      ...waiting.finish,
    ],
    "The second create may wait at either hop. Its generation must not overlap the first on the same lane.",
  );
  // Sources checked 2026-12-18 · ws.mux.fifo ws.mux.interleave live.interleave
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase("mux/fifo-default", "ws.mux.fifo " + parallel, target, [
    ...d.start,
    send("second", make("second", {}, {}, 1).client),
    ...b.start,
    ...b.finish,
    prefix("D", d.visible, 100),
    ...d.finish,
    ...exchange("second", make("second", {}, {}, 1)).slice(1),
  ]);
}

/** A server-side SSE transport has no lane scheduler. The gateway owns this queue. */
function viaHTTP(name: string, channel: Channel, index = 0): Pair {
  const wire = turn(name, {}, index);
  return {
    client: generationRequest("ws", api(channel), wire),
    upstream: generationRequest("sse", responsesAPI, wire),
    offered: generationReply("sse", responsesAPI, wire),
    expected: generationReply("ws", api(channel), wire),
    observation: wire.gate,
  };
}

// Monoize aligns per-connection active generation slots to 32 (matching MAX_NAMED_LANES=32
// and outbound mux::Hub MAX_ACTIVE=32) so multiplexed Monoize->Monoize hops never stall turns 17..32.
const ACTIVE_SLOTS = 32;

function* slots(): Plan {
  for (const http of [false, true]) {
    const create = http
      ? viaHTTP
      : (name: string, ch: Channel) => make(name, ch);
    const provider = http ? responsesTarget(astra, "sse") : target;
    const pending = Array.from({ length: ACTIVE_SLOTS }, (_, n) =>
      held("active" + n, create("slot" + n, lane(n))),
    );
    const extra = held(
      "waiting",
      create("thirtyThree", lane(ACTIVE_SLOTS)),
      http ? "active5" : undefined,
    );
    const wait = http
      ? [quiet("provider")]
      : [quiet("client", main, "task-" + ACTIVE_SLOTS)];
    // Sources checked 2026-12-18 · ws.mux.active ws.mux.interleave live.interleave ws.bridge.http
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield socketCase(
      "mux/slots-" + (http ? "http" : "socket"),
      "ws.mux.active " + parallel + (http ? " ws.bridge.http" : ""),
      provider,
      [
        ...pending.flatMap((p) => p.start),
        extra.submit,
        ...wait,
        ...pending[5].finish,
        extra.capture,
        extra.publish,
        extra.witness,
        ...extra.finish,
        ...pending
          .slice(6)
          .reverse()
          .flatMap((p) => p.finish),
        ...pending
          .slice(0, 5)
          .reverse()
          .flatMap((p) => p.finish),
      ],
      http
        ? "No thirty-third HTTP generation may start while all thirty-two slots including the default lane are active."
        : "The provider models a queued create. A native proxy can submit it before a slot frees.",
    );
  }
  const a = held("one", viaHTTP("firstHttp", lane(1)));
  const b = held("two", viaHTTP("secondHttp", lane(1), 1), a.key);
  const c = held("other", viaHTTP("otherHttp", lane(2)));
  // Sources checked 2026-12-18 · ws.bridge.http ws.mux.fifo ws.mux.interleave live.interleave
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase(
    "mux/http-fifo",
    "ws.bridge.http ws.mux.fifo " + parallel,
    responsesTarget(astra, "sse"),
    [
      ...a.start,
      b.submit,
      quiet("provider"),
      ...c.start,
      ...c.finish,
      quiet("provider"),
      prefix(a.key, a.visible),
      ...a.finish,
      b.capture,
      b.publish,
      b.witness,
      ...b.finish,
    ],
  );
}

function* isolation(): Plan {
  for (const clientKey of [0, 1] as const) {
    const left = { socket: "left", lane: "same" };
    const right = { socket: "right", lane: "same", clientKey };
    const first = held("left", make("fromLeft", left));
    const second = held("right", make("fromRight", right));
    // Sources checked 2026-12-18 · ws.mux.isolation ws.mux.interleave live.interleave
    // https://developers.openai.com/api/docs/guides/websocket-mode
    yield socketCase(
      "mux/isolate-" + clientKey,
      "ws.mux.isolation " + parallel,
      target,
      [
        ...first.start,
        ...second.start,
        ...second.finish,
        ...first.finish,
        ...exchange("wrong", miss("fromLeft", right)),
        ...exchange("correct", continuation("mine", "fromLeft", left, 1)),
        close("client", "left"),
        closed("client", "left", 1000),
        ...exchange("independent", make("afterClose", right, {}, 2)),
      ],
      "The same lane name on another socket cannot resolve an unstored parent.",
    );
  }
}

function* forking(): Plan {
  const parent = make("base", source);
  const child = held("child", continuation("child", "base", branch, 1));
  const own = held("root", continuation("root", "base", source, 1));
  const bound = beginAtProgress(child, branch);
  // Sources checked 2026-12-18 · ws.fork.parallel ws.mux.interleave live.interleave
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase(
    "fork/bind",
    "ws.fork.parallel " + parallel,
    branches,
    [
      ...exchange("before", parent),
      ...bound.begin,
      ...own.start,
      ...bound.resume,
      ...own.finish,
      ...child.finish,
      ...exchange("branch", continuation("newChild", "child", branch, 2)),
      ...exchange("main", continuation("newRoot", "root", source, 2)),
    ],
    "Observe the child's response.in_progress before submitting the source continuation.",
  );
  const plan = held("plan", continuation("planned", "seed", branch, 1));
  const current = held("default", continuation("original", "seed", {}, 1));
  // Sources checked 2026-12-18 · ws.fork.parallel ws.mux.interleave live.interleave
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase(
    "fork/default-source",
    "ws.fork.parallel " + parallel,
    branches,
    [
      ...exchange("seed", make("seed")),
      ...plan.start,
      prefix(plan.key, plan.visible.slice(0, 2)),
      ...current.start,
      ...plan.finish,
      ...current.finish,
      ...exchange(
        "new",
        make("newBranch", branch, { previous_response_id: null }, 2),
      ),
    ],
  );
  for (const status of [400, 500, 503]) {
    const request = ask({ previous_response_id: "resp_base", store: false });
    const issue =
      status === 400
        ? problem("invalid_request", "input", "Rejected suffix.")
        : problem("server_error", null, "Unavailable.", status);
    // Sources checked 2026-12-18 · ws.fork.preserve
    // https://developers.openai.com/api/docs/guides/websocket-mode
    yield chain("fork/failed-" + status, "ws.fork.preserve", branches, [
      parent,
      failure(request, issue, branch),
      continuation("stillAvailable", "base", source),
    ]);
    // Sources checked 2026-12-18 · ws.fork.same
    // https://developers.openai.com/api/docs/guides/websocket-mode
    yield chain("fork/same-lane-" + status, "ws.fork.same", branches, [
      parent,
      make("independent", branch),
      failure(request, issue, source),
      miss("base", source),
      continuation("stillOther", "independent", branch, 1),
      make("replacement", source, {}, 2),
    ]);
  }
  const restored = fullBranch();
  // Sources checked 2026-12-18 · ws.fork.eviction
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield chain("fork/missed", "ws.fork.eviction", branches, [
    parent,
    continuation("advanced", "base", source),
    miss("base", branch),
    restored,
    continuation("keep", "advanced", source, 2),
  ]);
  const busy = Array.from({ length: 15 }, (_, i) =>
    held("busy" + i, make("work" + i, lane(i), {}, 1)),
  );
  const failed = miss("base", branch);
  // Sources checked 2026-12-18 · ws.fork.eviction ws.mux.interleave live.interleave
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield socketCase(
    "fork/queued-too-late",
    "ws.fork.eviction " + parallel,
    branches,
    [
      ...exchange("parent", parent),
      ...own.start,
      ...busy.flatMap((p) => p.start),
      send("queued", failed.client),
      quiet("client", main, branch.lane),
      ...own.finish,
      ...exchange("queued", failed).slice(1),
      ...exchange("replay", restored),
      ...busy.reverse().flatMap((p) => p.finish),
    ],
    "The source finishes before the queued fork binds. The stale child must replay the old branch, without the new root turn.",
  );
}

function fullBranch() {
  const input = [
    user("Depart from base."),
    outputMessage(["⟦base⟧", " → base港"], "msg_base").full,
    user("Use this parent."),
  ];
  return make(
    "recoveredBranch",
    branch,
    { previous_response_id: null, input },
    2,
  );
}

export function* mux(): Plan {
  yield* syntax();
  yield* interleaving();
  yield* slots();
  yield* isolation();
  yield* forking();
}
