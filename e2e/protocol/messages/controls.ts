import { type Obj } from "../contract";
import { nativeGeneration, route, single, type Plan } from "../examples";
import { rejected } from "../fixtures/failure";
import {
  currentVersion,
  legacyVersion,
  messagesAPI,
  toolBlock,
} from "../fixtures/messages";
import {
  assistantTurn,
  beta,
  bill,
  body,
  call,
  cases,
  content,
  current,
  failure,
  format,
  lastOpus,
  lastSonnet,
  legacy,
  next,
  opus,
  plain,
  priorAnswer,
  rateHeaders,
  result,
  sonnet,
  system,
  tool,
  toolGate,
  toolInput,
  toolResult,
  user,
} from "./common";

const previousOpus = "claude-opus-4-5-20251101";
const workspace = "wrkspc_01CsFGLWCM3NjVPkF7X35GqF";
const profile = "usrprof_01DNV1MFndTWhBXHsqZGBxLj";
const profileHeaders = {
  "anthropic-workspace-id": workspace,
  "anthropic-user-profile-id": profile,
};
const short = { type: "ephemeral", ttl: "5m" };
const long = { type: "ephemeral", ttl: "1h" };

function* versions(): Plan {
  for (const version of [currentVersion, legacyVersion])
    for (const auth of ["bearer", "x-api-key"] as const) {
      const api = messagesAPI(version, undefined, {
        auth,
        headers: profileHeaders,
      });
      const input = body({
        system,
        messages: [user, priorAnswer, next],
        metadata: { user_id: "fixture_001" },
      });
      // Sources checked 2026-12-18 · msg.version msg.roles
      // https://platform.claude.com/docs/en/api/overview
      // https://platform.claude.com/docs/en/api/migration-2026-10-21
      // https://platform.claude.com/docs/en/api/messages/create
      yield* cases(
        "wire/" + version + "-" + auth,
        "msg.version msg.roles",
        plain(input, {
          replyHeaders: { ...rateHeaders, "anthropic-workspace-id": workspace },
        }),
        api,
      );
    }
  // Sources checked 2026-12-18 · msg.version
  // https://platform.claude.com/docs/en/api/overview
  // https://platform.claude.com/docs/en/api/migration-2026-10-21
  yield* cases(
    "wire/beta-query",
    "msg.version",
    plain(body({ thinking: { type: "adaptive" } }, opus)),
    beta("thinking-token-count-2026-05-13,files-api-2025-04-14", {
      path: "/v1/messages?beta=true",
      auth: "x-api-key",
      headers: profileHeaders,
    }),
  );
  yield* versionsWireAdjacent();
  for (const [name, value] of Object.entries({
    temperature: 0,
    top_p: 0.93,
    top_k: 5,
  })) {
    // Sources checked 2026-12-18 · msg.sampling
    // https://platform.claude.com/docs/en/api/migration-2026-10-21
    yield* cases(
      "wire/legacy-" + name,
      "msg.sampling",
      plain(body({ [name]: value }, previousOpus)),
      legacy,
    );
    // Sources checked 2026-12-18 · msg.sampling
    // https://platform.claude.com/docs/en/api/migration-2026-10-21
    yield* failure(
      "wire/new-" + name,
      "msg.sampling",
      body({ [name]: value }, previousOpus),
      "Remove " + name + ".",
    );
    const initial = name === "top_p" ? 0.99 : name === "temperature" ? 1 : 0;
    // Sources checked 2026-12-18 · msg.sampling
    // https://platform.claude.com/docs/en/api/migration-2026-10-21
    yield* failure(
      "wire/deprecated-" + name,
      "msg.sampling",
      body({ [name]: initial }),
      "Sampling parameters were removed.",
    );
    // Sources checked 2026-12-18 · msg.sampling
    // https://platform.claude.com/docs/en/api/migration-2026-10-21
    yield* failure(
      "wire/later-model-" + name,
      "msg.sampling",
      body({ [name]: value }, opus),
      "This model cannot change sampling settings.",
      legacy,
    );
  }
  // Sources checked 2026-12-18 · msg.sampling
  // https://platform.claude.com/docs/en/api/migration-2026-10-21
  yield* failure(
    "wire/sampling-conflict",
    "msg.sampling",
    body({ temperature: 1, top_p: 0.99 }, opus),
    "Use at most one sampling parameter.",
    legacy,
  );
  // Sources checked 2026-12-18 · msg.sampling
  // https://platform.claude.com/docs/en/api/migration-2026-10-21
  yield* failure(
    "wire/thinking-low-top-p",
    "msg.sampling",
    body(
      { top_p: 0.94, thinking: { type: "enabled", budget_tokens: 1024 } },
      previousOpus,
    ),
    "Thinking requires top_p of at least 0.95.",
    legacy,
  );
  // Sources checked 2026-12-18 · msg.sampling
  // https://platform.claude.com/docs/en/api/migration-2026-10-21
  yield* cases(
    "wire/thinking-upper-top-p",
    "msg.sampling",
    plain(
      body({
        top_p: 0.95,
        thinking: { type: "adaptive" },
      }),
    ),
    legacy,
  );
}

function* versionsWireAdjacent(): Plan {
  const context = [
    { type: "text", text: system },
    { type: "text", text: "Answer in Chinese." },
  ];
  // Sources checked 2026-12-18 · msg.roles
  // https://platform.claude.com/docs/en/api/messages/create
  yield* cases(
    "wire/adjacent",
    "msg.roles",
    plain(
      body({
        system: context,
        messages: [
          user,
          { role: "user", content: [{ type: "text", text: "North pier" }] },
          {
            role: "assistant",
            content: [{ type: "text", text: "Confirming." }],
          },
          priorAnswer,
          { role: "user", content: " No changes?\n" },
        ],
      }),
    ),
  );
  const prefill = {
    messages: [user, { role: "assistant", content: "It leaves at" }],
  };
  // Sources checked 2026-12-18 · msg.roles
  // https://platform.claude.com/docs/en/api/messages/create
  yield* cases(
    "wire/prefill",
    "msg.roles",
    plain(body(prefill, previousOpus), {}, [" 09", ":35."]),
    legacy,
  );
  // Sources checked 2026-12-18 · msg.roles msg.think.legacy
  // https://platform.claude.com/docs/en/api/messages/create
  // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
  yield* cases(
    "wire/prefill-thinking",
    "msg.roles msg.think.legacy",
    plain(
      body(
        {
          ...prefill,
          thinking: { type: "enabled", budget_tokens: 1024 },
        },
        previousOpus,
      ),
      {},
      [" 09", ":35."],
    ),
    legacy,
  );
  // Sources checked 2026-12-18 · msg.roles msg.structured
  // https://platform.claude.com/docs/en/api/messages/create
  // https://platform.claude.com/docs/en/build-with-claude/structured-outputs
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* failure(
    "wire/prefill-format",
    "msg.roles msg.structured",
    body(
      {
        ...prefill,
        output_config: { format },
      },
      previousOpus,
    ),
    "Prefill is not available with structured output.",
    legacy,
  );
  // Sources checked 2026-12-18 · msg.roles
  // https://platform.claude.com/docs/en/api/messages/create
  yield* failure(
    "wire/prefill-space",
    "msg.roles",
    body(
      {
        messages: [user, { role: "assistant", content: "It leaves at " }],
      },
      previousOpus,
    ),
    "The prefill ends with whitespace.",
    legacy,
  );
  for (const model of [
    sonnet,
    "claude-opus-4-6",
    "claude-mythos-preview",
    opus,
    lastOpus,
  ])
    // Sources checked 2026-12-18 · msg.roles
    // https://platform.claude.com/docs/en/api/messages/create
    yield* failure(
      "wire/no-prefill/" + model,
      "msg.roles",
      body(prefill, model),
      "Prefilling is unavailable on this model.",
    );
}

function* mid(): Plan {
  const turn = (text: string) => ({ role: "system", content: text });
  const marker = {
    ...turn("Use 24-hour times only once."),
    clear_at: "next_user_message",
  };
  const scope = "mid-conversation-system-clear-at-2026-08-21";
  const effortBeta = "mid-conversation-output-config-2026-07-01";
  const effort = {
    role: "system",
    content: [],
    output_config: { effort: "high" },
  };
  const active = assistantTurn([call]);
  const base = (messages: Obj[], more: Obj = {}, model = lastSonnet) =>
    body({ system, tools: [tool], messages, ...more }, model);
  // Sources checked 2026-12-18 · msg.midSystem
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* cases(
    "system/in-place",
    "msg.midSystem",
    plain(
      base([
        user,
        turn("Use English."),
        turn("Be concise."),
        priorAnswer,
        next,
      ]),
    ),
  );
  // Sources checked 2026-12-18 · msg.midSystem
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* cases(
    "system/current",
    "msg.midSystem",
    plain(base([user, marker])),
    beta(scope),
  );
  // Sources checked 2026-12-18 · msg.midSystem
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* cases(
    "system/expired",
    "msg.midSystem",
    plain(base([user, marker, active, toolResult()])),
    beta(scope),
  );
  yield* midSystemSticky(marker, scope, effortBeta, base);
  const config = { output_config: { effort: "low" } };
  const histories = {
    before: [user, priorAnswer, effort, next],
    after: [user, priorAnswer, next, effort],
    pending: [user, active, toolResult(), effort, priorAnswer, next],
    expired: [user, marker, active, toolResult(), effort],
    fresh: [
      user,
      active,
      toolResult([result, { type: "text", text: "Check next week." }]),
      effort,
    ],
  };
  for (const [name, messages] of Object.entries(histories))
    // Sources checked 2026-12-18 · msg.midEffort
    // https://platform.claude.com/docs/en/build-with-claude/effort-per-message
    yield* cases(
      "effort/" + name,
      "msg.midEffort",
      plain(base(messages, config)),
      beta(scope + "," + effortBeta),
    );
  // Sources checked 2026-12-18 · msg.midEffort
  // https://platform.claude.com/docs/en/build-with-claude/effort-per-message
  yield* failure(
    "effort/no-beta",
    "msg.midEffort",
    base(histories.before, config),
    "Extra output_config.",
  );
  for (const [name, model, thinking] of [
    ["unsupported", "claude-fable-5", "adaptive"],
    ["between", lastSonnet, "between_tools"],
    ["disabled", "claude-haiku-5-5", "disabled"],
  ])
    // Sources checked 2026-12-18 · msg.midEffort
    // https://platform.claude.com/docs/en/build-with-claude/effort-per-message
    yield* failure(
      "effort/conflict-" + name,
      "msg.midEffort",
      base(
        histories.before,
        {
          ...config,
          thinking: { type: thinking },
        },
        model,
      ),
      "Cannot change effort for this configuration.",
      beta(effortBeta),
    );
}

function* midSystemSticky(
  marker: { clear_at: string; role: string; content: string },
  scope: string,
  effortBeta: string,
  base: (messages: Obj[], more?: Obj, model?: string) => Obj,
): Plan {
  // Sources checked 2026-12-18 · msg.midSystem
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* cases(
    "system/sticky",
    "msg.midSystem",
    plain(base([user, { ...marker, clear_at: "never" }, priorAnswer, next])),
    beta(scope),
  );
  // Sources checked 2026-12-18 · msg.midSystem
  // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
  yield* failure(
    "system/without-beta",
    "msg.midSystem",
    base([user, marker]),
    "Unknown field clear_at.",
  );
  for (const [key, extra] of Object.entries({
    cache: {
      content: [{ type: "text", text: "Short.", cache_control: short }],
    },
    effort: { output_config: { effort: "low" } },
    tool: { content: [{ type: "tool_removal", name: tool.name }] },
  }))
    // Sources checked 2026-12-18 · msg.midSystem
    // https://platform.claude.com/docs/en/build-with-claude/mid-conversation-system-messages
    yield* failure(
      "system/conflict-" + key,
      "msg.midSystem",
      base([user, { ...marker, ...extra }]),
      "A turn-scoped system message accepts only plain text.",
      beta(scope + "," + effortBeta + ",inline-tools-2026-09-15"),
    );
}

function* generation(): Plan {
  for (const service_tier of ["auto", "standard_only"])
    for (const inference_geo of ["us", "global"]) {
      const input = body({
        max_tokens: 1537,
        service_tier,
        inference_geo,
        metadata: { user_id: "timetable:sample" },
        stop_sequences: ["[end]", "🚉", "\n\n---"],
      });
      const usage = bill(85, 19, {
        service_tier: service_tier === "auto" ? "priority" : "standard",
        inference_geo,
      });
      // Sources checked 2026-12-18 · msg.controls msg.stops msg.usage
      // https://platform.claude.com/docs/en/api/messages/create
      // https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons
      // https://platform.claude.com/docs/en/api/beta/messages/create
      yield* cases(
        "controls/" + service_tier + "-" + inference_geo,
        "msg.controls msg.stops msg.usage",
        plain(input, { usage, stop: "stop_sequence", stopSequence: "🚉" }),
      );
    }
  for (const model of [
    "claude-opus-4-6",
    "claude-opus-5",
    lastOpus,
    "claude-fable-5-2",
    "claude-mythos-5-2",
  ]) {
    const input = body({ speed: "fast" }, model);
    const speed = model === "claude-opus-4-6" ? "standard" : "fast";
    // Sources checked 2026-12-18 · msg.controls msg.usage
    // https://platform.claude.com/docs/en/api/messages/create
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* cases(
      "controls/fast-" + model,
      "msg.controls msg.usage",
      plain(input, { usage: bill(60, 20, { speed }) }),
      beta("fast-mode-2026-02-01"),
    );
  }
  for (const stop of ["max_tokens", "model_context_window_exceeded"]) {
    const input = body({ max_tokens: stop === "max_tokens" ? 18 : 4096 }, opus);
    // Sources checked 2026-12-18 · msg.stops
    // https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons
    yield* cases(
      "stop/" + stop,
      "msg.stops",
      plain(input, { stop }, ["The return", " departure at"]),
    );
  }
  yield* generationStructureSchema();
}

function* generationStructureSchema(): Plan {
  const structured = body(
    { output_config: { format }, tools: [{ ...tool, strict: true }] },
    opus,
  );
  const parts = ['{"time":"09:35",', '"offset":null}'];
  // Sources checked 2026-12-18 · msg.structured
  // https://platform.claude.com/docs/en/build-with-claude/structured-outputs
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* cases(
    "structure/schema",
    "msg.structured",
    plain(structured, {}, parts),
  );
  // Sources checked 2026-12-18 · msg.structured
  // https://platform.claude.com/docs/en/build-with-claude/structured-outputs
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* cases(
    "structure/strict-call",
    "msg.structured",
    content(
      structured,
      [toolBlock(call.id, call.name, call.input, toolInput)],
      toolGate,
      { stop: "tool_use" },
    ),
  );
  // Sources checked 2026-12-18 · msg.structured
  // https://platform.claude.com/docs/en/build-with-claude/structured-outputs
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* cases(
    "structure/old",
    "msg.structured",
    plain(body({ output_format: format }), {}, parts),
    messagesAPI(legacyVersion, "structured-outputs-2025-11-13"),
    "Legacy beta request shape.",
  );
  // Sources checked 2026-12-18 · msg.structured msg.stops
  // https://platform.claude.com/docs/en/build-with-claude/structured-outputs
  // https://platform.claude.com/docs/en/api/beta/messages/create
  // https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons
  yield* cases(
    "structure/truncated",
    "msg.structured msg.stops",
    plain(
      { ...structured, max_tokens: 10 },
      { stop: "max_tokens", usage: bill(79, 10) },
      ['{"time"', ':"09'],
    ),
  );
  // Sources checked 2026-12-18 · msg.structured
  // https://platform.claude.com/docs/en/build-with-claude/structured-outputs
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* failure(
    "structure/citations",
    "msg.structured",
    {
      ...structured,
      messages: [
        {
          role: "user",
          content: [
            {
              type: "document",
              source: {
                type: "text",
                media_type: "text/plain",
                data: "Timetable",
              },
              citations: { enabled: true },
            },
            { type: "text", text: "Cite." },
          ],
        },
      ],
    },
    "Citations are incompatible with structured output.",
  );
}

function* cache(): Plan {
  const intro = "North, East, South. ".repeat(1700);
  const input = body({
    tools: [{ ...tool, cache_control: long }],
    system: [{ type: "text", text: intro, cache_control: long }],
    messages: [
      {
        role: "user",
        content: [
          {
            type: "text",
            text: "Schedules. ".repeat(500),
            cache_control: short,
          },
        ],
      },
      priorAnswer,
      next,
    ],
    cache_control: short,
  });
  const stats = bill(56, 17, {
    cache_read_input_tokens: 4096,
    cache_creation_input_tokens: 3072,
    cache_creation: {
      ephemeral_5m_input_tokens: 1024,
      ephemeral_1h_input_tokens: 2048,
    },
  });
  // Sources checked 2026-12-18 · msg.cache msg.usage
  // https://platform.claude.com/docs/en/build-with-claude/prompt-caching
  // https://platform.claude.com/docs/en/api/messages/create
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* cases(
    "cache/mixed",
    "msg.cache msg.usage",
    plain(input, {
      usage: stats,
      startUsage: { ...stats, output_tokens: 1 },
      deltaUsage: {
        input_tokens: 56,
        cache_read_input_tokens: 4096,
        cache_creation_input_tokens: 3072,
        output_tokens: 17,
      },
    }),
  );
  const marked = { type: "text", text: intro, cache_control: long };
  const auto = body({
    cache_control: long,
    messages: [{ role: "user", content: [marked] }],
  });
  // Sources checked 2026-12-18 · msg.cache.limits
  // https://platform.claude.com/docs/en/build-with-claude/prompt-caching
  yield* cases("cache/same", "msg.cache.limits", plain(auto));
  // Sources checked 2026-12-18 · msg.cache.limits
  // https://platform.claude.com/docs/en/build-with-claude/prompt-caching
  yield* failure(
    "cache/conflict",
    "msg.cache.limits",
    { ...auto, cache_control: short },
    "The final automatic marker conflicts with the explicit TTL.",
  );
  // Sources checked 2026-12-18 · msg.cache.limits
  // https://platform.claude.com/docs/en/build-with-claude/prompt-caching
  yield* failure(
    "cache/too-many",
    "msg.cache.limits",
    body({
      system: [marked, marked, marked, marked],
      cache_control: short,
    }),
    "At most four cache breakpoints.",
  );
  // Sources checked 2026-12-18 · msg.cache.limits
  // https://platform.claude.com/docs/en/build-with-claude/prompt-caching
  yield* failure(
    "cache/bad-order",
    "msg.cache.limits",
    body({ system: [{ ...marked, cache_control: short }, marked] }),
    "Longer cache entries must precede shorter ones.",
  );
  yield* cacheWarm(auto);
}

function* cacheWarm(auto: Obj): Plan {
  const warm = { ...auto, max_tokens: 0 };
  const usage = bill(8, 0, {
    cache_creation_input_tokens: 5200,
    cache_creation: {
      ephemeral_5m_input_tokens: 0,
      ephemeral_1h_input_tokens: 5200,
    },
  });
  // Sources checked 2026-12-18 · msg.cache.zero
  // https://platform.claude.com/docs/en/api/messages/create
  yield single(
    "messages/cache/warm",
    "msg.cache.zero",
    route("messages", sonnet),
    nativeGeneration(
      "json",
      current,
      content(
        warm,
        [],
        { control: "no-output" },
        { stop: "max_tokens", usage },
      ),
    ),
  );
  // Sources checked 2026-12-18 · msg.cache.zero
  // https://platform.claude.com/docs/en/api/messages/create
  yield* rejected(
    "messages/cache/streaming",
    "msg.cache.zero",
    current,
    warm,
    {
      message: "Streaming is not supported for pre-warming.",
    },
    { modes: ["sse"] },
  );
  for (const [tag, extra] of Object.entries({
    forced: { tools: [tool], tool_choice: { type: "any" } },
    format: { output_config: { format } },
    budget: { thinking: { type: "enabled", budget_tokens: 1024 } },
  }))
    // Sources checked 2026-12-18 · msg.cache.zero
    // https://platform.claude.com/docs/en/api/messages/create
    yield* rejected(
      "messages/cache/warm-reject-" + tag,
      "msg.cache.zero",
      current,
      { ...warm, ...extra },
      { message: "Incompatible with zero output tokens." },
      { modes: ["json"] },
    );
}

function* diagnostics(): Plan {
  const previous_message_id = "msg_01cached154";
  const details = {
    system: (system + " ").repeat(920),
    tools: [tool],
    cache_control: short,
    messages: [user, priorAnswer, next],
  };
  for (const key of [
    "off",
    "first",
    "hit",
    "expired",
    "pending",
    "system_changed",
    "model_changed",
    "tools_changed",
    "messages_changed",
    "previous_message_not_found",
    "unavailable",
  ]) {
    const diagnostics = {
      previous_message_id: key === "first" ? null : previous_message_id,
    };
    const input = body({
      ...details,
      ...(key === "off" ? {} : { diagnostics }),
    });
    const reason =
      key === "pending"
        ? null
        : {
            type: key,
            ...(key.endsWith("_changed")
              ? { cache_missed_input_tokens: 4993 }
              : {}),
          };
    const result = ["off", "first", "hit", "expired"].includes(key)
      ? null
      : { cache_miss_reason: reason };
    const usage =
      key === "hit"
        ? bill(70, 11, { cache_read_input_tokens: 4993 })
        : bill(5063, 11);
    // Sources checked 2026-12-18 · msg.diagnostics
    // https://platform.claude.com/docs/en/build-with-claude/cache-diagnostics
    yield* cases(
      "cache/diagnostics-" + key,
      "msg.diagnostics",
      plain(input, { common: { diagnostics: result }, usage }),
    );
  }
}

function* billing(): Plan {
  const enabled = "user-profiles-billing-2026-10-01";
  const api = beta(enabled, { headers: profileHeaders });
  for (const bill_to of ["self", "user_profile"]) {
    // Sources checked 2026-12-18 · msg.billing
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* cases(
      "billing/" + bill_to,
      "msg.billing",
      plain(body({ billing_policy: { type: "billing_policy", bill_to } })),
      api,
    );
  }
  for (const [code, status] of Object.entries({
    user_profile_required: 400,
    linked_billing_required: 403,
    linked_organization_billing_unavailable: 402,
    linked_organization_spend_limit_reached: 402,
    user_profile_not_billable: 403,
    user_profile_billing_not_authorized: 403,
  })) {
    const request = body({
      billing_policy: {
        type: "billing_policy",
        bill_to: code === "linked_billing_required" ? "self" : "user_profile",
      },
    });
    // Sources checked 2026-12-18 · msg.billing msg.errors
    // https://platform.claude.com/docs/en/api/beta/messages/create
    // https://platform.claude.com/docs/en/api/errors
    yield* rejected(
      "messages/billing/" + code,
      "msg.billing msg.errors",
      code === "user_profile_required" ? beta(enabled) : api,
      request,
      {
        status,
        type:
          status === 402
            ? "billing_error"
            : status === 403
              ? "permission_error"
              : "invalid_request_error",
        message: "Billing diagnostic: " + code,
        extra: { details: { error_code: code } },
      },
    );
  }
}

export function* controls(): Plan {
  yield* versions();
  yield* mid();
  yield* generation();
  yield* cache();
  yield* diagnostics();
  yield* billing();
}
