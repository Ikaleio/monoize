import {
  both,
  json,
  live,
  request,
  signal,
  type Headers,
  type Mode,
  type Obj,
} from "../contract";
import {
  type Generation,
  type Interface,
  type Plan,
  generationRequest,
  nativeGeneration,
  route,
  same,
  single,
  variants,
} from "../examples";
import { claudeError } from "../fixtures/errors";
import { thoughtBlock } from "../fixtures/messages";
import {
  assistantTurn,
  content,
  lastOpus,
  next,
  plain,
  rawSignature,
  sse,
  thought,
  toolResult,
  user,
} from "../messages/common";
import {
  api,
  boundText,
  ccBoth,
  ccRequest,
  essential,
  fields,
  instructions,
  local,
  mainHeaders,
  metadata,
  oauth,
  observed318,
  query,
  read,
  readUse,
  readResult,
} from "./claude";

const target = route("messages", lastOpus);
const app = "2.1.352";
const start = "msg_01threadMain";
const threadId = "thrd_example_x1";
const original = "req_01ccIssued01";
const betas = {
  old: "message-threads-2026-08-12",
  current: "message-threads-2026-12-01",
};

function generate(mode: Mode, channel: Interface, wire: Generation) {
  const sample =
    mode === "json" ? { ...wire, body: { ...wire.body, stream: false } } : wire;
  return nativeGeneration(mode, channel, sample);
}

function* threads(): Plan {
  const opening = { type: "create" };
  yield* threadsThreadAugust(opening);
  const beta = [essential, betas.current, "effort-2025-11-24"].join(",");
  const current = (i: number, thread?: string) =>
    api(
      app,
      beta,
      mainHeaders,
      thread ? "/v1/messages/threads/" + thread + "/messages?beta=true" : query,
      i,
    );
  const create = {
    ...fields,
    tools: [read],
    system: instructions(app),
    thread: opening,
    messages: [user],
    diagnostics: { previous_message_id: null },
  };
  const extend = (id: string, msg: Obj) => ({
    ...fields,
    previous_message_id: id,
    diagnostics: { previous_message_id: id },
    messages: [msg],
  });
  for (const position of ["start", "delta", "both"]) {
    const reply = (id: string, n: number, thread_id: string) => {
      const thread = { thread_id, expires_at: "2031-01-01T00:0" + n + ":00Z" };
      return plain(
        n === 1
          ? create
          : extend(n === 2 ? start : "msg_02private", n === 2 ? next : user),
        {
          id,
          complete: { thread },
          start: position !== "delta" ? { thread } : {},
          delta: position !== "start" ? { thread } : {},
          replyHeaders: {
            "request-id": "req_cc_private_" + n,
            "x-cc-thread-turn": "free",
          },
        },
        ["Private " + n, " answer."],
      );
    };
    yield* threadsThreadDecember(current, position, reply);
  }
  const one = "thrd_first";
  const two = "thrd_second";
  const state = (thread_id: string) => ({
    thread_id,
    expires_at: "2031-01-01T00:05:00Z",
  });
  // Sources checked 2026-12-18 · cc.thread.v2
  // Claude Code 2.1.352 Linux x64 · functions 43327–43328 at 0x100681bd and 0x100684e7, parser 43329 at 0x100687da.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/2.1.352
  yield* variants(
    "cc/thread/distinct",
    "cc.thread.v2",
    both,
    target,
    (mode) => [
      generate(
        mode,
        current(1),
        plain(create, { id: "msg_first", common: { thread: state(one) } }, [
          "One",
          " dock.",
        ]),
      ),
      generate(
        mode,
        current(2),
        plain(
          { ...create, messages: [next] },
          { id: "msg_second", common: { thread: state(two) } },
          ["Two", " routes."],
        ),
      ),
      generate(
        mode,
        current(3, two),
        plain(extend("msg_second", user), {
          id: "msg_third",
          common: { thread: state(two) },
        }),
      ),
      generate(
        mode,
        current(4, one),
        plain(extend("msg_first", next), {
          id: "msg_fourth",
          common: { thread: state(one) },
        }),
      ),
    ],
  );
  // Sources checked 2026-12-18 · cc.thread.v2
  // Claude Code 2.1.352 Linux x64 · functions 43327–43328 at 0x100681bd and 0x100684e7, parser 43329 at 0x100687da.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/2.1.352
  yield* variants("cc/thread/missing", "cc.thread.v2", both, target, (mode) => {
    const message = extend("msg_lost", next);
    const error = claudeError(
      "Thread unavailable.",
      "not_found_error",
      404,
      {},
      { details: { error_code: "thread_not_found" } },
    );
    return same(
      generationRequest(mode, current(4, "thrd_lost"), { body: message }),
      error,
      mode === "sse" ? { control: "rejected" } : undefined,
    );
  });
}

function* threadsThreadDecember(
  current: (i: number, thread?: string) => Interface,
  position: string,
  reply: (id: string, n: number, thread_id: string) => Generation,
): Plan {
  // Sources checked 2026-12-18 · cc.thread.v2
  // Claude Code 2.1.352 Linux x64 · functions 43327–43328 at 0x100681bd and 0x100684e7, parser 43329 at 0x100687da.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/2.1.352
  yield* variants(
    "cc/thread/december-" + position,
    "cc.thread.v2",
    both,
    target,
    (mode) => [
      generate(mode, current(1), reply(start, 1, threadId)),
      generate(mode, current(2, threadId), reply("msg_02private", 2, threadId)),
      generate(mode, current(3, threadId), reply("msg_03private", 3, threadId)),
    ],
    "Claude Code 2.1.352 associates thread.thread_id with the returned message ID. The server TTL is synthetic.",
  );
}

function* threadsThreadAugust(opening: { type: string }): Plan {
  const oldBeta = observed318 + "," + betas.old;
  const old = (i: number) => api("2.1.318", oldBeta, mainHeaders, query, i);
  const edit = { edits: [{ type: "clear_thinking_20251015", keep: "all" }] };
  // Sources checked 2026-12-18 · cc.thread
  // Claude Code 2.1.318 profile. Claude Code 2.1.316 macOS arm64 · module 512 starts at file byte 260605243.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://platform.claude.com/docs/en/build-with-claude/message-threads
  yield* variants(
    "cc/thread/august",
    "cc.thread",
    ["sse"] as const,
    target,
    (mode) => [
      generate(
        mode,
        old(1),
        boundText(
          ccRequest({ thread: opening, tools: [read] }),
          { id: start, replyHeaders: { "request-id": original } },
          ["North", " dock."],
        ),
      ),
      generate(
        mode,
        old(2),
        boundText(
          {
            ...fields,
            context_management: edit,
            thread: { type: "continue", previous_message_id: start },
            messages: [next],
            diagnostics: { previous_message_id: start },
          },
          {
            id: "msg_02threadMain",
            replyHeaders: { "request-id": "req_01ccIssued02" },
          },
        ),
      ),
    ],
  );
}

function windows(status = "allowed_warning", slow = "active"): Headers {
  const limits = {
    status,
    reset: "1798001100",
    "representative-claim": "five_hour",
    "5h-status": status,
    "5h-utilization": "0.821",
    "5h-reset": "1798001100",
    "5h-surpassed-threshold": "0.8",
    "7d-status": "allowed",
    "7d-utilization": "0.27",
    "7d-reset": "1798325101",
    "7d-surpassed-threshold": "0.25",
    "overage-status": "allowed",
    "overage-in-use": "false",
    "overage-scope": "organization",
    "overage-period-monthly-utilization": "0.071",
    "overage-period-channel-utilization": "0.025",
    "overage-reset": "1798732800",
    "slow-status": slow,
    "slow-retry-after": "6",
    "slow-max-wait": "120",
    "slow-budget-reset": "1798001500",
    "slow-budget-utilization": "0.328",
    "slow-offer": "treatment",
    "grace-5h-utilization": "0.2",
    "grace-7d-utilization": "0.06",
    fallback: "available",
    "upgrade-paths": "max,extra_usage",
  };
  return {
    "request-id": original,
    ...Object.fromEntries(
      Object.entries(limits).map(([k, v]) => [
        "anthropic-ratelimit-unified-" + k,
        v,
      ]),
    ),
  };
}

function* limits(): Plan {
  for (const dispatch of ["v2s", "v2d", "v2p"])
    for (const limit of ["slow", "extended"]) {
      const descriptor = api("2.1.316", observed318, {
        ...mainHeaders,
        "anthropic-usage-limit": limit,
        "anthropic-dispatch-id": dispatch,
        "x-claude-code-prev-tool-durations": "Read=35",
      });
      // Sources checked 2026-12-18 · cc.headers cc.limits
      // Claude Code 2.1.316 macOS arm64 · bundled 243.js byte 289080, 356.js bytes 31923–32713, 512.js byte 2722184.
      // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
      // https://code.claude.com/docs/en/llm-gateway-protocol
      yield* ccBoth(
        "limits/" + dispatch + "-" + limit,
        "cc.headers cc.limits",
        boundText(ccRequest({}, "2.1.316"), {
          replyHeaders: windows(),
        }),
        descriptor,
        "Header names from the CLI. Usage fractions and staff-independent routing examples are synthetic.",
      );
    }
  for (const [status, code] of [
    [429, "slot_busy"],
    [429, "weekly_limit"],
    [429, "budget_exhausted"],
    [529, "ineligible"],
    [529, "off"],
    [429, "not_needed"],
  ] as const) {
    const input = ccRequest({}, "2.1.316");
    const descriptor = api("2.1.316", observed318, {
      ...mainHeaders,
      "anthropic-usage-limit": "slow",
    });
    const reply = claudeError(
      "Request delayed.",
      status === 429 ? "rate_limit_error" : "overloaded_error",
      status,
      {
        ...windows("rejected", code),
        "request-id": "req_01wireFailure",
        "retry-after": "7",
        "retry-after-ms": "6750",
        "x-should-retry": "true",
        "x-claude-code-route-final-answer": "1",
        "x-cc-tender-quilt": "1",
        "anthropic-ratelimit-unified-overage-disabled-reason":
          "overage_not_provisioned",
      },
    );
    // Sources checked 2026-12-18 · cc.headers cc.limits
    // Claude Code 2.1.316 macOS arm64 · bundled 243.js byte 289080, 356.js bytes 31923–32713, 512.js byte 2722184.
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
    // https://code.claude.com/docs/en/llm-gateway-protocol
    yield* variants(
      "cc/limits/rejected-" + code,
      "cc.headers cc.limits",
      both,
      target,
      (mode) =>
        same(
          generationRequest(mode, descriptor, { body: input }),
          reply,
          mode === "json" ? undefined : { control: "rejected" },
        ),
    );
  }
  // Sources checked 2026-12-18 · cc.limits
  // Claude Code 2.1.316 macOS arm64 · bundled 243.js byte 289080, 356.js bytes 31923–32713, 512.js byte 2722184.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield* ccBoth(
    "limits/fallback",
    "cc.limits",
    boundText(ccRequest({}, "2.1.316"), { replyHeaders: windows() }),
    api("2.1.316", observed318, {
      ...mainHeaders,
      "x-is-refusal-fallback": "true",
      "x-cc-fallback-latched-by": "req_priorCC",
      "x-cc-fallback-from-model": "claude-fable-5",
      "x-cc-fallback-category": "general_harms",
      "x-cc-fallback-trigger": "refusal",
      "x-cc-original-request-id": "req_priorCC",
    }),
    "Extension retention probe. The fallback transport hint values are synthetic.",
  );
}

function* cache(): Plan {
  const names = [
    observed318,
    "prompt-caching-evict-2026-05-12",
    "cache-keepalive-2026-09-03",
  ].join(",");
  const channel = api("2.1.316", names, mainHeaders, query, 71, "gzip");
  const touch = api(
    "2.1.316",
    oauth + ",cache-keepalive-2026-09-03",
    {},
    "/v1/messages/cache_touch",
    72,
  );
  const input = ccRequest(
    {
      system: [
        ...instructions("2.1.316"),
        { type: "text", text: "Cache a synthetic prefix. ".repeat(4050) },
      ],
    },
    "2.1.316",
  );
  // Sources checked 2026-12-18 · cc.cache
  // Claude Code 2.1.316 macOS arm64 · bundled 512.js bytes 232226, 240736 and 2716798.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield* variants(
    "cc/cache/keepalive",
    "cc.cache",
    both,
    target,
    (mode) => [
      generate(
        mode,
        channel,
        boundText(input, {
          id: "msg_01CcActive",
          replyHeaders: {
            "request-id": original,
            "anthropic-cache-keepalive": "active",
          },
        }),
      ),
      same(
        request(
          touch.path!,
          { request_id: original },
          { auth: "bearer", headers: touch.headers },
        ),
        {
          status: 204,
        },
      ),
    ],
    "The CLI awaits a successful cache_touch. The mock uses an empty acknowledgment.",
  );
  // Sources checked 2026-12-18 · cc.cache
  // Claude Code 2.1.316 macOS arm64 · bundled 512.js bytes 232226, 240736 and 2716798.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield* ccBoth(
    "cache/evict",
    "cc.cache",
    boundText(
      ccRequest(
        {
          cache_control: { ...local, evict_on_complete: true },
          messages: [
            { role: "user", content: [{ type: "text", text: "Last task." }] },
          ],
        },
        "2.1.316",
      ),
    ),
    channel,
  );
  // Sources checked 2026-12-18 · cc.cache
  // Claude Code 2.1.316 macOS arm64 · bundled 512.js bytes 232226, 240736 and 2716798.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield* ccBoth(
    "cache/no-keepalive",
    "cc.cache",
    boundText(input, { replyHeaders: { "request-id": "req_inactive" } }),
    api("2.1.316", observed318, mainHeaders),
  );
}

function* recovery(): Plan {
  const advisor = "claude-sonnet-4-6";
  const examples: Record<string, string> = {
    beta: "Unexpected value(s) `effort-2025-11-24` for the `anthropic-beta` header",
    multiBeta:
      "Unexpected value(s) `dangerous-tool-use-2026-09-03`, `effort-2025-11-24` for the `anthropic_beta` header",
    advisor:
      "tools.0: Input tag 'advisor_20260301' does not match any of the expected tags",
    adaptive: "thinking.type: adaptive thinking is not supported",
    control: "output_config.effort: Extra inputs are not permitted",
    betaField: "context_management: Extra inputs are not permitted",
    strict: "tools.0.strict: Extra inputs are not permitted",
    unprocessable: "messages.0.content.0: Invalid content block",
    deferred: "tools.0.defer_loading: Extra inputs are not permitted",
    role: 'messages.1.role: Unexpected role "system"',
    marker:
      "messages.1.content.0.cache_control: Extra inputs are not permitted",
    binding:
      "messages.1.content.0: thinking block is bound to a different conversation",
    signature: "messages.1.content.0: Invalid `signature` in `thinking` block",
    retired: "Automatic gateway review is unavailable.",
  };
  yield* recoveryCcRecovery(advisor, examples);
  const count = api(
    "2.1.316",
    observed318 + ",token-counting-2024-11-01",
    {
      "x-claude-code-request-class": "auxiliary",
    },
    "/v1/messages/count_tokens?beta=true",
  );
  const payload = {
    model: lastOpus,
    system: instructions("2.1.316"),
    tools: [read],
    messages: [user],
    thinking: { type: "adaptive" },
    context_management: {
      edits: [{ type: "clear_thinking_20251015", keep: "all" }],
    },
  };
  // Sources checked 2026-12-18 · cc.count
  // Claude Code 2.1.316 macOS arm64 · bundled 243.js byte 119302 (SDK path). The full body is a compatibility probe.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield single(
    "cc/count",
    "cc.count",
    target,
    same(
      request(count.path!, payload, {
        headers: count.headers,
        auth: count.auth,
      }),
      json(
        {
          input_tokens: 7204,
          context_management: { original_input_tokens: 7204 },
        },
        200,
        {
          "request-id": "req_CCcount",
        },
      ),
    ),
  );
}

function* recoveryCcRecovery(
  advisor: string,
  examples: Record<string, string>,
): Plan {
  for (const [tag, message] of Object.entries(examples)) {
    const retired = tag === "retired";
    const all =
      observed318 +
      (tag === "advisor"
        ? ",advisor-tool-2026-03-01"
        : tag === "multiBeta"
          ? ",dangerous-tool-use-2026-09-03"
          : tag === "deferred"
            ? ",advanced-tool-use-2025-11-20"
            : "");
    const input = ccRequest({
      ...(tag === "advisor" ? { model: advisor, max_tokens: 4096 } : {}),
      tools:
        tag === "advisor"
          ? [
              {
                type: "advisor_20260301",
                name: "advisor",
                model: "claude-opus-4-8",
              },
            ]
          : tag === "deferred"
            ? [
                { ...read, defer_loading: true },
                { ...read, name: "ReadNow" },
              ]
            : tag === "strict"
              ? [{ ...read, strict: true }]
              : [read],
      messages:
        tag === "binding" || tag === "signature"
          ? [
              user,
              assistantTurn([
                tag === "binding"
                  ? thought
                  : { ...thought, signature: "broken" },
                readUse,
              ]),
              toolResult([readResult]),
            ]
          : tag === "marker" || tag === "role"
            ? [
                user,
                {
                  role: "system",
                  content: [
                    {
                      type: "text",
                      text: "Careful.",
                      ...(tag === "marker" ? { cache_control: local } : {}),
                    },
                  ],
                },
              ]
            : [user],
      ...(retired ? { system: instructions("2.1.318").slice(0, 1) } : {}),
      metadata: metadata(retired ? { fallback_check: 1 } : {}),
    });
    const extra = retired
      ? { details: { error_code: "auto_mode_gateway_check_retired" } }
      : {};
    const headers: Headers =
      tag === "binding"
        ? {
            "anthropic-thinking-prefix-mismatch":
              "block=messages.1.content.0;kind=prefix_binding_mismatch",
          }
        : {};
    const response = claudeError(
      message,
      "invalid_request_error",
      tag === "unprocessable" ? 422 : 400,
      headers,
      extra,
    );
    // Sources checked 2026-12-18 · cc.rejection
    // Claude Code 2.1.318 profile · https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
    // Claude Code 2.1.316 macOS arm64 · bundled 390.js bytes 57497 and 59425, 512.js bytes 1591651 and 1597503.
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
    // https://code.claude.com/docs/en/llm-gateway-protocol
    // https://platform.claude.com/docs/en/agents-and-tools/tool-use/advisor-tool
    yield* variants(
      "cc/recovery/" + tag,
      "cc.rejection",
      both,
      tag === "advisor" ? route("messages", advisor) : target,
      (mode) =>
        same(
          generationRequest(
            mode,
            api(
              "2.1.318",
              all,
              retired
                ? { "x-claude-code-request-class": "auxiliary" }
                : mainHeaders,
            ),
            { body: input },
          ),
          response,
          mode === "json" ? undefined : { control: "rejected" },
        ),
      "The gateway forwards the exact diagnostic once. Recovery belongs to the client.",
    );
  }
}

export function* claudeState(): Plan {
  yield* threads();
  yield* cache();
  yield* limits();
  yield* recovery();
  yield* cliRecovery();
}

function* cliRecovery(): Plan {
  const version = "2.1.316";
  const old = "claude-sonnet-4-6";
  const fallback = api(version, observed318, {
    ...mainHeaders,
    "x-stainless-timeout": "300",
  });
  for (const [tag, model, limit, budget] of [
    ["manual", old, 64000, 63999],
    ["smaller", old, 32768, 4096],
    ["adaptive", lastOpus, 64000, 0],
  ] as const) {
    const { output_config, ...base } = ccRequest({}, version);
    const settings = budget
      ? {
          thinking: {
            type: "enabled",
            budget_tokens: budget,
            display: "omitted",
          },
        }
      : { output_config };
    const wire = boundText({
      ...base,
      model,
      max_tokens: limit,
      ...settings,
      stream: false,
    });
    // Sources checked 2026-12-18 · cc.fallback
    // Claude Code 2.1.316 macOS arm64 · bundled 103.js byte 3267, 512.js bytes 2662973 and 2814423, 243.js byte 176360.
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
    // https://code.claude.com/docs/en/llm-gateway-protocol
    yield single(
      "cc/nonstream-" + tag,
      "cc.fallback",
      route("messages", model),
      nativeGeneration("json", fallback, wire),
      "The CLI applies its limit before it submits this request.",
    );
  }
  const reduced = api(
    version,
    essential +
      ",interleaved-thinking-2025-05-14,context-management-2025-06-27,token-counting-2024-11-01",
    { "x-claude-code-request-class": "auxiliary" },
    "/v1/messages/count_tokens?beta=true",
  );
  for (const [tag, model, thinking] of [
    ["none", lastOpus, null],
    ["manual", old, { type: "enabled", budget_tokens: 1024 }],
    ["adaptive", lastOpus, { type: "adaptive" }],
  ] as const) {
    const messages = thinking
      ? [user, assistantTurn([thought, readUse]), toolResult([readResult])]
      : [user];
    const body = {
      model,
      messages,
      tools: [read],
      ...(thinking ? { thinking } : {}),
    };
    // Sources checked 2026-12-18 · cc.count.client
    // Claude Code 2.1.316 macOS arm64 · bundled 512.js bytes 982404–983976, 149.js byte 156200.
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
    // https://code.claude.com/docs/en/llm-gateway-protocol
    yield single(
      "cc/count-" + tag,
      "cc.count.client",
      route("messages", model),
      same(
        request(reduced.path!, body, {
          headers: reduced.headers,
          auth: "bearer",
        }),
        json({ input_tokens: thinking ? 676 : 362 }, 200, {
          "request-id": "req_cc_reduced",
        }),
      ),
    );
  }
  const channel = api(
    version,
    observed318 + ",thinking-resumption-2026-07-17",
    mainHeaders,
  );
  for (const [tag, nested, top] of [
    ["event", undefined, true],
    ["delta", true, undefined],
    ["priority", false, true],
    ["absent", undefined, undefined],
  ] as const) {
    const progress = thoughtBlock(
      ["Check the north", " pier schedule"],
      rawSignature,
    );
    progress.changes[0].estimated_tokens = null;
    progress.changes[1].estimated_tokens = null;
    const wire = content(
      ccRequest(
        { thinking: { type: "adaptive", display: "summarized" } },
        version,
      ),
      [progress],
      live(signal("north", "reasoning"), signal("pier", "reasoning")),
      {
        stop: "max_tokens",
        common: { input_transformations: [] },
        delta: nested === undefined ? {} : { resumable: nested },
      },
    );
    if (top !== undefined) wire.events[wire.events.length - 2].resumable = top;
    // Sources checked 2026-12-18 · cc.resumption
    // Claude Code 2.1.316 macOS arm64 · bundled 149.js byte 153938, 512.js bytes 2778057 and 2814645.
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
    // https://code.claude.com/docs/en/llm-gateway-protocol
    yield* sse("cc/resumable-" + tag, "cc.resumption", wire, channel);
  }
}
