import {
  check,
  close,
  closed,
  inspect,
  json,
  live,
  observe,
  offer,
  quiet,
  send,
  signal,
  specimen,
  stream,
  type Mode,
  type Obj,
  type Step,
} from "../contract";
import { matches, oneOf, optional } from "../match";
import {
  type Generation,
  type Plan,
  dialogue,
  responsesTarget,
} from "../examples";
import {
  astra,
  functionItem,
  item,
  outputMessage,
  respond,
  responses,
} from "../fixtures/responses";
import { exchange, split } from "../output";
import {
  developer,
  exampleParts,
  follow,
  input,
  model62,
  result,
  text,
  timeTool,
  timed,
  user,
} from "../responses/common";
import {
  encrypted,
  high,
  reasoningUsage,
  stateless,
} from "../responses/reasoning";
import { type Channel, chain, held, main, miss, socketCase } from "./common";
import { toSocket } from "./transport";

const delta = "bridge.incremental";
const invalidate = "bridge.reset";
const options: Obj = {
  ...stateless,
  tools: [timeTool],
  tool_choice: "auto",
  parallel_tool_calls: false,
  reasoning: { effort: "medium" },
  text: { verbosity: "low" },
  prompt_cache_key: "auto-connection",
  prompt_cache_options: { ttl: "30m" },
  service_tier: "default",
};
const originInput = [developer(), user("Check the north pier.")];
const aside = outputMessage(["Checking the", " board."], "msg_check", {
  phase: "commentary",
});
const first = functionItem("fc_initial", "call_initial", "departure", [
  '{"port":"nor',
  'th"}',
]);
const responseItems = [encrypted, aside.full, first.full];
const prefix = [...originInput, ...responseItems];
const fresh = [result("initial", "North at 09:35"), user("Confirm the time.")];
const full = [...prefix, ...fresh];
const initialId = "resp_prefixA";
const nextId = "resp_prefixB";
const lastId = "resp_prefixC";
const texts = ["Confirmed", " at 09:35."];
const common = {
  reasoning: options.reasoning,
  text: options.text,
  prompt_cache_key: options.prompt_cache_key,
  prompt_cache_options: { mode: "implicit", ttl: "30m" },
  service_tier: "default",
};
const out = live(signal("Checking", "text", 1), signal("th", "arguments", 2));
const original = responses(
  input(originInput, options),
  [item(encrypted), aside, first],
  out,
  {
    id: initialId,
    usage: reasoningUsage,
    common: { ...common, previous_response_id: null },
  },
);

function automatic(mode: Mode, named = false) {
  return responsesTarget(astra, "ws", {
    transport: mode === "ws" ? "follow" : "prefer_ws",
    auto_prefix: true,
    continuation: true,
    multiplex: named,
    fork: named,
  });
}

function latest(
  inputItems: Obj[],
  prior: string | null = null,
  extra: Obj = {},
  model = astra,
  id = nextId,
  messageId = "msg_checked",
  n = 1,
) {
  const controls = { ...options, ...extra };
  const body = input(
    inputItems,
    { ...controls, ...(prior ? { previous_response_id: prior } : {}) },
    model,
  );
  const wire = respond(
    body,
    texts,
    {
      id,
      common: {
        ...common,
        previous_response_id: prior,
        reasoning: controls.reasoning,
        text: controls.text,
        service_tier:
          controls.service_tier === "fast" ? "priority" : controls.service_tier,
        prompt_cache_key: controls.prompt_cache_key,
        prompt_cache_options: {
          mode: "implicit",
          ...(controls.prompt_cache_options as Obj),
        },
      },
    },
    messageId,
  );
  return timed(wire, n);
}

function tags(mode: Mode, base: string, wsTag: string) {
  return mode === "ws" ? base + " " + wsTag : base;
}

function* reuse(): Plan {
  for (const mode of ["ws", "sse", "json"] as const) {
    const target = automatic(mode);
    const initial = toSocket(mode, original);
    const next = toSocket(mode, latest(full), latest(fresh, initialId));
    const answer = outputMessage(texts, "msg_checked").full;
    const subsequent = [...full, answer, user(follow)];
    const last = toSocket(
      mode,
      latest(subsequent, null, {}, astra, lastId, "msg_final", 2),
      latest([user(follow)], nextId, {}, astra, lastId, "msg_final", 2),
    );
    // Sources checked 2026-12-18 · bridge.incremental ws.auto.delta
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
    yield dialogue(
      "ws/auto/only-suffix/" + mode,
      tags(mode, delta, "ws.auto.delta"),
      mode,
      target,
      [initial, next, last],
      "Only the gateway uses the generated parent. On every turn the caller submits a full standalone history.",
    );
    const append = [...fresh, high, user("Use the high-effort setting.")];
    // Sources checked 2026-12-18 · bridge.incremental ws.auto.delta
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
    yield dialogue(
      "ws/auto/append-setting/" + mode,
      tags(mode, delta, "ws.auto.delta"),
      mode,
      target,
      [
        initial,
        toSocket(
          mode,
          latest([...prefix, ...append]),
          latest(append, initialId),
        ),
      ],
    );
    if (mode !== "json") {
      const flags = { include_obfuscation: false };
      const down = { ...latest(full), streamOptions: flags };
      const up = { ...latest(fresh, initialId), streamOptions: flags };
      // Sources checked 2026-12-18 · bridge.incremental ws.auto.delta
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
      yield dialogue(
        "ws/auto/delivery/" + mode,
        tags(mode, delta, "ws.auto.delta"),
        mode,
        target,
        [initial, toSocket(mode, down, up)],
      );
    }
    // Sources checked 2026-12-18 · bridge.incremental ws.auto.delta
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
    yield dialogue(
      "ws/auto/explicit-parent/" + mode,
      tags(mode, delta, "ws.auto.delta"),
      mode,
      target,
      [initial, toSocket(mode, latest(fresh, initialId))],
      "Keep an explicit caller-owned parent, even though no full prefix is present.",
    );
  }
  const native = toSocket("ws", original);
  const fullNext = latest(full);
  const summary = {
    ...fullNext,
    body: { ...fullNext.body, previous_response_id: null },
  };
  // Sources checked 2026-12-18 · ws.auto.invalidate
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield chain(
    "auto/null-reset",
    "ws.auto.invalidate",
    automatic("ws"),
    [native, toSocket("ws", summary)],
    "A caller-supplied null explicitly starts a fresh chain in this profile.",
  );
  // Sources checked 2026-12-18 · ws.auto.delta
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield chain(
    "auto/off",
    "ws.auto.delta",
    responsesTarget(astra, "ws", { continuation: true, auto_prefix: false }),
    [native, toSocket("ws", fullNext)],
  );
  const one = responses(
    input(originInput, options),
    [aside],
    live("Checking", "board."),
    {
      id: "resp_only",
      common: { ...common, previous_response_id: null },
    },
  );
  // Sources checked 2026-12-18 · ws.auto.delta
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield chain(
    "auto/equal",
    "ws.auto.delta",
    automatic("ws"),
    [
      toSocket("ws", one),
      toSocket(
        "ws",
        latest([...originInput, aside.full]),
        latest([], "resp_only"),
      ),
    ],
    "A complete exact prefix permits an empty suffix.",
  );
}

function* resets(): Plan {
  const edits: Record<string, Obj[]> = {
    early: [developer("Different rules."), ...full.slice(1)],
    user: [originInput[0], user("Check the north pier. "), ...full.slice(2)],
    reorder: [originInput[1], originInput[0], ...full.slice(2)],
    shortened: [developer(), user(follow)],
    missingCipher: [...originInput, ...full.slice(3)],
    differentCipher: [
      ...originInput,
      { ...encrypted, encrypted_content: "gAAAAABfb3RoZXI=" },
      ...full.slice(3),
    ],
    summary: [
      ...originInput,
      { ...encrypted, summary: [{ type: "summary_text", text: "Changed" }] },
      ...full.slice(3),
    ],
    phase: [
      ...full.slice(0, 3),
      { ...aside.full, phase: "final_answer" },
      ...full.slice(4),
    ],
    content: [
      ...full.slice(0, 3),
      outputMessage(["Changed."], "msg_check", { phase: "commentary" }).full,
      ...full.slice(4),
    ],
    shape: [
      developer(),
      user([text("Check the north pier.")]),
      ...full.slice(2),
    ],
    args: [
      ...full.slice(0, 4),
      { ...first.full, arguments: '{ "port": "north" }' },
      ...fresh,
    ],
    changedCall: [
      ...full.slice(0, 4),
      { ...first.full, call_id: "call_new" },
      result("new", "North at 09:35"),
      fresh[1],
    ],
    firstItemOnly: originInput,
  };
  yield* resetsAutoEdit(edits);
}

function* resetsAutoEdit(edits: Record<string, Obj[]>): Plan {
  const controls: Record<string, Obj> = {
    tools: { tools: [{ ...timeTool, description: "Use all tables." }] },
    parameters: { tools: [{ ...timeTool, strict: false }] },
    choice: { tool_choice: "none" },
    parallel: { parallel_tool_calls: true },
    store: { store: true },
    reasoning: { reasoning: { effort: "high" } },
    summary: { reasoning: { effort: "medium", summary: "auto" } },
    include: { include: [] },
    service: { service_tier: "fast" },
    cache: { prompt_cache_key: "other" },
    ttl: { prompt_cache_options: { ttl: "12h" } },
    text: { text: { verbosity: "medium" } },
  };
  for (const mode of ["ws", "sse", "json"] as const) {
    const target = automatic(mode);
    const initial = toSocket(mode, original);
    const covers = tags(mode, invalidate, "ws.auto.invalidate");
    for (const [name, edited] of Object.entries(edits)) {
      // Sources checked 2026-12-18 · bridge.reset ws.auto.invalidate
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
      // https://developers.openai.com/api/docs/guides/websocket-mode
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
      yield dialogue(
        "ws/auto/edit-" + name + "/" + mode,
        covers,
        mode,
        target,
        [initial, toSocket(mode, latest(edited))],
      );
    }
    for (const [name, more] of Object.entries(controls)) {
      const value = latest(full, null, more);
      // Sources checked 2026-12-18 · bridge.reset ws.auto.invalidate
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
      // https://developers.openai.com/api/docs/guides/websocket-mode
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
      yield dialogue(
        "ws/auto/property-" + name + "/" + mode,
        covers,
        mode,
        target,
        [initial, toSocket(mode, value)],
      );
    }
    // Sources checked 2026-12-18 · bridge.reset ws.auto.invalidate
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    yield dialogue(
      "ws/auto/model/" + mode,
      covers,
      mode,
      { ...target, models: { [model62]: model62 } },
      [initial, toSocket(mode, latest(full, null, {}, model62))],
    );
    const damaged = responses(
      input(originInput, options),
      [item(encrypted), aside, first],
      out,
      {
        id: initialId,
        status: "failed",
        error: { code: "server_error", message: "Last turn failed." },
        common,
      },
    );
    // Sources checked 2026-12-18 · bridge.reset ws.auto.invalidate
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    yield dialogue(
      "ws/auto/terminal-failed/" + mode,
      covers,
      mode,
      target,
      [toSocket(mode, damaged), toSocket(mode, latest(full))],
      "An uncommitted result is ineligible as a previous-response baseline.",
    );
  }
  const next = { socket: "fresh" };
  // Sources checked 2026-12-18 · ws.auto.invalidate
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield socketCase("auto/reset-socket", "ws.auto.invalidate", automatic("ws"), [
    ...exchange("first", toSocket("ws", original)),
    close("client", main),
    closed("client", main),
    ...exchange(
      "fresh",
      toSocket("ws", latest(full), latest(full), next, next),
    ),
  ]);
}

function* isolation(): Plan {
  for (const mode of ["ws", "sse", "json"] as const) {
    const ch = (key: 0 | 1): Channel => ({ socket: key ? "peer2" : "peer1" });
    const owner = toSocket(mode, original, original, ch(0), ch(0));
    const other = toSocket(mode, latest(full), latest(full), ch(1), ch(1));
    other.client.clientKey = 1;
    const mine = toSocket(
      mode,
      latest(full, null, {}, astra, "resp_mine", "msg_mine", 2),
      latest(fresh, initialId, {}, astra, "resp_mine", "msg_mine", 2),
      ch(0),
      ch(0),
    );
    // Sources checked 2026-12-18 · bridge.reset ws.auto.isolation
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    yield dialogue(
      "ws/auto/identity/" + mode,
      tags(mode, invalidate, "ws.auto.isolation"),
      mode,
      automatic(mode),
      [owner, other, mine],
      "Two client credentials share a provider and cache key. Neither may inherit the other's unstored parent.",
    );
  }
  const a = { lane: "A" };
  const b = { lane: "B" };
  const different = responses(
    input(originInput, options),
    [item(encrypted), aside, first],
    out,
    {
      id: "resp_peer",
      common,
    },
  );
  const scoped = (wire: Generation, ch: Channel, remote = wire) =>
    toSocket("ws", wire, remote, ch, ch);
  // Sources checked 2026-12-18 · ws.auto.isolation
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield chain(
    "auto/named",
    "ws.auto.isolation",
    automatic("ws", true),
    [
      scoped(original, a),
      scoped(different, b),
      scoped(latest(full), a, latest(fresh, initialId)),
      scoped(
        latest(full, null, {}, astra, "resp_b", "msg_b"),
        b,
        latest(fresh, "resp_peer", {}, astra, "resp_b", "msg_b"),
      ),
    ],
    "Even identical histories have lane-local baselines. Prefer the local history to an implicit cross-lane fork.",
  );
}

function* recovery(): Plan {
  for (const mode of ["ws", "sse", "json"] as const) {
    const first = toSocket(mode, original);
    const expected = latest(full);
    const reduced = toSocket(mode, expected, latest(fresh, initialId));
    const fallback = toSocket(mode, expected);
    const rejection = miss("prefixA").offered;
    const plan: Step[] = [
      ...exchange("before", first),
      send("extension", reduced.client),
      inspect("extension", reduced.upstream),
      quiet("provider"),
      offer("extension", rejection),
      inspect("retry", fallback.upstream, "extension"),
    ];
    if (mode === "json")
      plan.push(
        offer("retry", fallback.offered),
        check("extension", fallback.expected, "collect", "retry"),
      );
    else {
      if (!("first" in expected.gate))
        throw new Error("Expected an incremental fallback");
      const [head, tail] = split(fallback.offered, expected.gate);
      plan.push(
        offer("retry", head, "head"),
        observe("extension", expected.gate, "retry"),
        offer("retry", tail, "tail"),
        check("extension", fallback.expected),
      );
    }
    plan.push(quiet("provider", undefined, undefined, 200));
    // Sources checked 2026-12-18 · bridge.retry ws.auto.invalidate
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://developers.openai.com/api/reference/resources/responses/websocket-events
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    yield specimen(
      "ws/auto/retry/" + mode,
      tags(mode, "bridge.retry", "ws.auto.invalidate"),
      mode,
      automatic(mode),
      plan,
      "The provider explicitly rejects the internally chosen parent before acceptance. Replay the entire original input once.",
    );
  }
  const lost = miss("prefixA", {}, { ...options, input: fresh });
  // Sources checked 2026-12-18 · bridge.retry ws.auto.invalidate
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  yield chain(
    "auto/explicit-miss",
    "bridge.retry ws.auto.invalidate",
    automatic("ws"),
    [toSocket("ws", original), lost],
    "An explicit parent cannot be silently replaced. Return the provider error as supplied.",
  );
  const cut = timed(
    respond(
      input(fresh, { ...options, previous_response_id: initialId }),
      exampleParts,
      {
        id: nextId,
        common: { ...common, previous_response_id: initialId },
      },
    ),
    1,
  );
  const visible = timed(
    respond(input(full, options), exampleParts, {
      id: nextId,
      common: { ...common, previous_response_id: null },
    }),
    1,
  );
  const missingEnd = (wire: Generation) => ({
    ...wire,
    events: wire.events.slice(0, -1),
    disconnect: true,
  });
  // Sources checked 2026-12-18 · bridge.retry ws.auto.invalidate live.failure
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://developers.openai.com/api/reference/resources/responses/websocket-events
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield socketCase(
    "auto/no-partial-retry",
    "bridge.retry ws.auto.invalidate live.failure",
    automatic("ws"),
    [
      ...exchange("start", toSocket("ws", original)),
      ...exchange(
        "partial",
        toSocket("ws", missingEnd(visible), missingEnd(cut)),
      ),
      quiet("provider", undefined, undefined, 200),
    ],
  );
}

export function* incrementalSessions(): Plan {
  yield* reuse();
  yield* resets();
  yield* isolation();
  yield* recovery();
  yield* uncertain();
  yield* simultaneous();
}

function* uncertain(): Plan {
  for (const mode of ["ws", "sse", "json"] as const) {
    const first = toSocket(mode, original);
    const fullRequest = latest(full);
    const upstream = latest(fresh, initialId);
    for (const count of [0, 2]) {
      const retry = toSocket(mode, fullRequest, upstream);
      retry.offered = stream("ws", retry.offered.feed!.frames.slice(0, count), {
        disconnect: true,
      });
      if (mode === "json" || (mode === "sse" && count === 0)) {
        retry.expected = json(
          {
            error: {
              type: oneOf("server_error", "upstream_error"),
              param: optional(null),
              message: matches(".+"),
              code: optional(oneOf(matches(".+"), null)),
            },
          },
          502,
        );
      } else {
        retry.expected = stream(
          mode,
          retry.expected.feed!.frames.slice(0, count),
          { disconnect: true },
        );
      }
      retry.observation = {
        control: mode === "json" ? "collect" : "interrupted",
      };
      // Sources checked 2026-12-18 · bridge.retry
      // https://developers.openai.com/api/docs/guides/websocket-mode
      // https://developers.openai.com/api/reference/resources/responses/websocket-events
      yield specimen(
        "ws/auto/uncertain-" + mode + "-" + count,
        "bridge.retry",
        mode,
        automatic(mode),
        [
          ...exchange("start", first),
          ...exchange("uncertain", retry),
          quiet("provider", undefined, undefined, 300),
        ],
        "The provider received an automatically shortened request. No rejection confirms that replay would be safe.",
      );
    }
    const changed = [
      ...prefix,
      result("initial", "The timetable changed."),
      fresh[1],
      outputMessage(texts, "msg_checked").full,
      user(follow),
    ];
    // Sources checked 2026-12-18 · bridge.reset ws.auto.invalidate
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
    // https://developers.openai.com/api/docs/guides/websocket-mode
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    yield dialogue(
      "ws/auto/edited-tool-result-" + mode,
      tags(mode, invalidate, "ws.auto.invalidate"),
      mode,
      automatic(mode),
      [
        first,
        toSocket(mode, fullRequest, upstream),
        toSocket(
          mode,
          latest(changed, null, {}, astra, "resp_changed", "msg_changed", 2),
        ),
      ],
    );
    if (mode === "ws") continue;
    const after = { socket: "after-remote-close" };
    // Sources checked 2026-12-18 · bridge.reset
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
    // https://developers.openai.com/api/docs/guides/websocket-mode
    yield specimen(
      "ws/auto/provider-reconnect-" + mode,
      invalidate,
      mode,
      automatic(mode),
      [
        ...exchange("start", first),
        close("provider", main),
        closed("provider", main),
        ...exchange(
          "restored",
          toSocket(mode, fullRequest, fullRequest, {}, after),
        ),
      ],
      "After losing the remote socket, restore the complete input under the same HTTP credential and cache key.",
    );
  }
}

function* simultaneous(): Plan {
  const a = { lane: "earlier" };
  const b = { lane: "later" };
  const south = functionItem("fc_second", "call_second", "departure", [
    '{"port":"sou',
    'th"}',
  ]);
  const incoming = responses(
    input(originInput, options),
    [item(encrypted), south],
    live(signal("sou", "arguments", 1), signal("th", "arguments", 1)),
    {
      id: "resp_independent",
      common: { ...common, previous_response_id: null },
    },
  );
  const left = held("first", toSocket("ws", original, original, a, a));
  const right = held("second", toSocket("ws", incoming, incoming, b, b));
  const reply = [result("second", "18:10")];
  const own = [...originInput, encrypted, south.full, ...reply];
  const current = latest(
    own,
    null,
    {},
    astra,
    "resp_secondAnswer",
    "msg_second",
    2,
  );
  const remote = latest(
    reply,
    "resp_independent",
    {},
    astra,
    "resp_secondAnswer",
    "msg_second",
    2,
  );
  // Sources checked 2026-12-18 · ws.auto.isolation bridge.incremental live.interleave
  // https://developers.openai.com/api/docs/guides/websocket-mode
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L519-L615
  yield socketCase(
    "auto/same-cache-key",
    "ws.auto.isolation bridge.incremental live.interleave",
    automatic("ws", true),
    [
      ...left.start,
      ...right.start,
      ...right.finish,
      ...left.finish,
      ...exchange("secondAnswer", toSocket("ws", current, remote, b, b)),
      ...exchange(
        "firstAnswer",
        toSocket("ws", latest(full), latest(fresh, initialId), a, a),
      ),
    ],
    "The newer lane completes first. Each later request uses its own parent and tool ID.",
  );
}
