import { both, live, signal, type Obj } from "../contract";
import {
  type Generation,
  type Plan,
  nativeGeneration,
  route,
  variants,
} from "../examples";
import { textBlock, wholeBlock } from "../fixtures/messages";
import {
  assistantTurn,
  beta,
  bill,
  body,
  cases,
  content,
  failure,
  lastOpus,
  lastSonnet,
  next,
  opus,
  plain,
  sse,
  system,
  tool,
  user,
} from "./common";
import { searchCall, searchResult, searchTool, startSearch } from "./server";

export const primary = "claude-fable-5";
export const fallbackBeta = "server-side-fallback-2026-07-01";
const latest = beta(fallbackBeta);
const earlier = beta("server-side-fallback-2026-06-01");
const manual = "fallback-credit-2026-07-01";
const credit = beta(manual);
const cap = "msg.fallback";
const creditCap = "msg.credit";
const token = "credit_00syntheticOnly_A7";
const reason = {
  type: "refusal",
  category: "general_harms",
  explanation: "This request cannot be completed.",
};
const prefix = ["First check", " the tide. "];
const finish = ["The ferry", " leaves at 09:35."];
const direct = {
  type: "fallback",
  from: { model: primary },
  to: { model: opus },
  trigger: { type: "refusal", category: "general_harms" },
};
const iteration = (
  type: string,
  model: string,
  input_tokens: number,
  output_tokens: number,
) => ({
  type,
  model,
  input_tokens,
  output_tokens,
  cache_creation_input_tokens: 0,
  cache_read_input_tokens: 0,
  cache_creation: null,
});

function use(partial: boolean, sticky = false) {
  const iterations = [
    ...(sticky ? [] : [iteration("message", primary, 128, partial ? 13 : 0)]),
    iteration("fallback_message", opus, 177, 21),
  ];
  return {
    usage: bill(177, 21, { iterations }),
    startUsage: bill(partial ? 128 : 177, 1),
    deltaUsage: {
      input_tokens: 177,
      output_tokens: 21,
      cache_read_input_tokens: 0,
      cache_creation_input_tokens: 0,
      iterations,
    },
  };
}

export function handoff(input: Obj, id: string, partial: boolean): Generation {
  const billing = use(partial);
  const full = content(
    input,
    [wholeBlock(direct), textBlock(finish)],
    live("ferry", "09:35"),
    {
      ...billing,
      id,
      model: opus,
    },
  );
  if (!partial) return full;
  const streamed = content(
    input,
    [textBlock(prefix), wholeBlock(direct), textBlock(finish)],
    live("First check", "09:35"),
    {
      ...billing,
      id,
      model: primary,
    },
  );
  return { ...full, events: streamed.events, gate: streamed.gate };
}

function* nativeFallback(): Plan {
  for (const [kind, fallbacks] of [
    ["default", "default"],
    ["explicit", [{ model: opus }]],
    [
      "overrides",
      [
        {
          model: opus,
          max_tokens: 6000,
          speed: "standard",
          thinking: { type: "adaptive", display: "omitted" },
          output_config: { effort: "high" },
        },
      ],
    ],
  ] as const)
    for (const partial of [false, true]) {
      const result = handoff(
        body({ fallbacks }, primary),
        "msg_switch",
        partial,
      );
      // Sources checked 2026-12-18 · msg.fallback msg.fallback.boundary msg.usage
      // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
      // https://platform.claude.com/docs/en/api/messages/create
      // https://platform.claude.com/docs/en/api/beta/messages/create
      yield* cases(
        "fallback/" + kind + (partial ? "-partial" : "-initial"),
        cap + " msg.fallback.boundary msg.usage",
        result,
        latest,
        "A mid-output fallback retains the declined text on SSE. The final JSON message excludes that text.",
      );
    }
  // Sources checked 2026-12-18 · msg.fallback
  // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
  yield* cases(
    "fallback/old-list",
    cap,
    handoff(body({ fallbacks: [{ model: opus }] }, primary), "msg_old", false),
    earlier,
  );
  // Sources checked 2026-12-18 · msg.fallback
  // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
  yield* failure(
    "fallback/no-old-default",
    cap,
    body({ fallbacks: "default" }, primary),
    "Use a model list under this beta.",
    earlier,
  );
  for (const [tag, fallbacks] of Object.entries({
    self: [{ model: primary }],
    duplicate: [{ model: opus }, { model: opus }],
    empty: [],
    many: [
      { model: lastOpus },
      { model: opus },
      { model: "claude-opus-4-7" },
      { model: "claude-sonnet-4-6" },
    ],
  }))
    // Sources checked 2026-12-18 · msg.fallback
    // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
    yield* failure(
      "fallback/invalid-" + tag,
      cap,
      body({ fallbacks }, primary),
      "Invalid fallback list.",
      latest,
    );
  // Sources checked 2026-12-18 · msg.fallback
  // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
  yield* failure(
    "fallback/no-haiku-list",
    cap,
    body({ fallbacks: [{ model: opus }] }, "claude-haiku-5-5"),
    "No explicit fallback support.",
    latest,
  );
  const haikuDetails = {
    ...reason,
    recommended_model: null,
    fallback_credit_token: null,
    fallback_has_prefill_claim: null,
  };
  // Sources checked 2026-12-18 · msg.fallback
  // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
  yield* cases(
    "fallback/haiku-default",
    cap,
    content(
      body({ fallbacks: "default" }, "claude-haiku-5-5"),
      [],
      { control: "no-output" },
      {
        stop: "refusal",
        usage: bill(64, 0),
        startUsage: bill(64, 0),
        complete: { stop_details: haikuDetails },
        delta: { stop_details: haikuDetails },
      },
    ),
    latest,
  );
  yield* nativeFallbackSecondStage();
}

function* nativeFallbackSecondStage(): Plan {
  const secondStage = handoff(
    body({ fallbacks: [{ model: opus }] }, primary),
    "msg_again",
    true,
  );
  // Sources checked 2026-12-18 · msg.fallback.boundary
  // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
  yield* sse(
    "fallback/second-stage",
    "msg.fallback.boundary",
    { ...secondStage, gate: live("ferry", "09:35") },
    latest,
    "The replacement model must stream its own payload before it finishes.",
  );

  const history = [
    user,
    assistantTurn([direct, { type: "text", text: finish.join("") }]),
    next,
  ];
  const sticky = body({ fallbacks: "default", messages: history }, primary);
  // Sources checked 2026-12-18 · msg.fallback
  // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
  yield* cases(
    "fallback/sticky",
    cap,
    plain(sticky, { ...use(false, true), model: opus }),
    latest,
  );
  const request = body(
    { tools: [searchTool], fallbacks: [{ model: opus }] },
    primary,
  );
  const previous = handoff(request, "msg_after_web", true);
  const sequence = content(
    request,
    [
      startSearch(),
      wholeBlock(searchResult),
      textBlock(prefix),
      wholeBlock(direct),
      textBlock(finish),
    ],
    live("First check", "09:35"),
    { ...use(true), id: "msg_after_web" },
  );
  // Sources checked 2026-12-18 · msg.fallback.boundary
  // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
  yield* cases(
    "fallback/after-server",
    "msg.fallback.boundary",
    {
      ...previous,
      events: sequence.events,
      gate: sequence.gate,
    },
    latest,
    "The complete tool result precedes the switch. JSON has no declined partial text.",
  );
  const changed = handoff(
    body(
      {
        fallbacks: "default",
        thinking: { type: "adaptive" },
        tools: [tool],
        messages: [
          user,
          assistantTurn([
            { type: "thinking", thinking: "", signature: "YWxsb3dlZA==" },
            { type: "text", text: "Checked." },
          ]),
          next,
        ],
      },
      primary,
    ),
    "msg_drop",
    true,
  );
  const transformations = [
    {
      type: "thinking_dropped",
      path: "messages.1.content.0",
      reason: "model_binding_mismatch",
    },
  ];
  changed.events[0].message = {
    ...(changed.events[0].message as Obj),
    input_transformations: [],
  };
  changed.events[changed.events.length - 2].input_transformations =
    transformations;
  changed.result.input_transformations = transformations;
  // Sources checked 2026-12-18 · msg.fallback.boundary msg.think.binding
  // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
  // https://platform.claude.com/docs/en/build-with-claude/preserved-thinking
  yield* cases(
    "fallback/replaces-transformations",
    "msg.fallback.boundary msg.think.binding",
    changed,
    beta(fallbackBeta + ",thinking-binding-controls-2026-08-01"),
  );
  yield* nativeFallbackFallbackDeclined();
}

function* nativeFallbackFallbackDeclined(): Plan {
  for (const category of [
    "cyber",
    "bio",
    "frontier_llm",
    "reasoning_extraction",
    "general_harms",
    "cryptanalysis",
    null,
  ]) {
    const declined = {
      ...reason,
      category,
      explanation: category === null ? null : reason.explanation,
      fallback_credit_token: null,
      fallback_has_prefill_claim: null,
      recommended_model: category === "reasoning_extraction" ? null : opus,
    };
    // Sources checked 2026-12-18 · msg.stops msg.fallback
    // https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons
    // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
    yield* cases(
      "fallback/declined-" + (category ?? "unclassified"),
      "msg.stops msg.fallback",
      content(
        body({ fallbacks: [{ model: opus }] }, primary),
        [],
        { control: "no-output" },
        {
          stop: "refusal",
          complete: { stop_details: declined },
          delta: { stop_details: declined },
          startUsage: bill(128, 0),
          usage: bill(128, 0),
        },
      ),
      latest,
      "A later model is temporarily unavailable. The first refusal remains distinguishable from transport failure.",
    );
  }
  const mapped = {
    type: "fallback",
    from: { model: lastSonnet },
    to: { model: "claude-sonnet-5" },
    trigger: { type: "refusal", category: null },
  };
  // Sources checked 2026-12-18 · msg.fallback
  // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
  yield* cases(
    "fallback/between-tools",
    cap,
    content(
      body(
        {
          fallbacks: [{ model: "claude-sonnet-5" }],
          thinking: { type: "between_tools" },
        },
        lastSonnet,
      ),
      [wholeBlock(mapped), textBlock(finish)],
      live("ferry", "09:35"),
      {
        model: "claude-sonnet-5",
        usage: bill(270, 52, {
          iterations: [
            iteration("message", lastSonnet, 190, 0),
            iteration("fallback_message", "claude-sonnet-5", 270, 52),
          ],
        }),
        deltaUsage: {
          output_tokens: 52,
          iterations: [
            iteration("message", lastSonnet, 190, 0),
            iteration("fallback_message", "claude-sonnet-5", 270, 52),
          ],
        },
      },
    ),
    latest,
  );
}

function* unsafeBoundary(): Plan {
  for (const block of ["tool_use", "server_tool_use", "mcp_tool_use"]) {
    const server = block === "server_tool_use";
    const remote = block === "mcp_tool_use";
    const api = remote ? beta(fallbackBeta + ",mcp-client-2025-11-20") : latest;
    const input = body(
      {
        fallbacks: [{ model: opus }],
        tools: remote
          ? [{ type: "mcp_toolset", mcp_server_name: "rail" }]
          : server
            ? [searchTool]
            : [tool],
        ...(remote
          ? {
              mcp_servers: [
                { type: "url", name: "rail", url: "https://rail.invalid/mcp" },
              ],
            }
          : {}),
      },
      primary,
    );
    const id = server
      ? searchCall.id
      : remote
        ? "mcptoolu_01open"
        : "toolu_01open";
    const start = {
      type: block,
      id,
      input: {},
      name: server ? "web_search" : "sail",
      ...(remote ? { server_name: "rail" } : {}),
    };
    const stop_details = {
      ...reason,
      recommended_model: null,
      fallback_credit_token: null,
      fallback_has_prefill_claim: null,
    };
    const initial = content(
      input,
      [],
      { control: "no-output" },
      { stop: "refusal", delta: { stop_details } },
    );
    const head = server ? '{"query":"north' : '{"port":"north';
    const events = [
      initial.events[0],
      { type: "content_block_start", index: 0, content_block: start },
      {
        type: "content_block_delta",
        index: 0,
        delta: { type: "input_json_delta", partial_json: head },
      },
      {
        type: "content_block_delta",
        index: 0,
        delta: { type: "input_json_delta", partial_json: " dock" },
      },
      { type: "content_block_stop", index: 0 },
      ...initial.events.slice(1),
    ];
    // Sources checked 2026-12-18 · msg.fallback.boundary
    // https://platform.claude.com/docs/en/build-with-claude/refusals-and-fallback
    yield* sse(
      "fallback/refused-inside-" + block,
      "msg.fallback.boundary",
      {
        ...initial,
        events,
        gate: live(signal("north", "arguments"), signal("dock", "arguments")),
      },
      api,
      "The provider declines while tool input is open. No fallback call or invented complete object may appear.",
    );
  }
}

function* manualCredit(): Plan {
  const input = body({ system, messages: [user] }, primary);
  for (const prefill of [false, true])
    for (const mode of ["string", "object", "strict", "best_effort"]) {
      const stop_details = {
        ...reason,
        fallback_credit_token: token,
        fallback_has_prefill_claim: prefill,
      };
      const declined = content(
        input,
        prefill ? [textBlock(prefix)] : [],
        prefill ? live("First", "tide") : { control: "no-output" },
        {
          stop: "refusal",
          delta: { stop_details },
          complete: { stop_details },
          usage: bill(231, prefill ? 12 : 0),
          startUsage: bill(231, prefill ? 1 : 0),
        },
      );
      const partial = { type: "text", text: "First check the tide." };
      const retry = body(
        {
          system,
          messages: prefill ? [user, assistantTurn([partial])] : [user],
          fallback_credit_token:
            mode === "string"
              ? token
              : mode === "object"
                ? { token }
                : { token, mode },
        },
        opus,
      );
      const fallback_credit = { status: { type: "redeemed" } };
      const redeemed = plain(
        retry,
        {
          id: "msg_retryA",
          usage: bill(187, 21, { fallback_credit }),
          deltaUsage: { output_tokens: 21, fallback_credit },
        },
        finish,
      );
      // Sources checked 2026-12-18 · msg.credit
      // https://platform.claude.com/docs/en/build-with-claude/fallback-credit
      yield* variants(
        "messages/credit/" + mode + "-" + prefill,
        creditCap,
        both,
        route("messages", primary, { models: { [opus]: opus } }),
        (mode) => [
          nativeGeneration(mode, credit, declined),
          nativeGeneration(mode, credit, redeemed),
        ],
      );
    }
  yield* manualCreditBestEffort();
  // Sources checked 2026-12-18 · msg.credit
  // https://platform.claude.com/docs/en/build-with-claude/fallback-credit
  yield* failure(
    "credit/best-effort-fallbacks",
    creditCap,
    body(
      {
        fallback_credit_token: { mode: "best_effort", token },
        fallbacks: "default",
      },
      primary,
    ),
    "Cannot combine fallback routing with a credit.",
    beta(manual + "," + fallbackBeta),
  );
  const absent = {
    ...reason,
    fallback_credit_token: null,
    fallback_has_prefill_claim: null,
  };
  // Sources checked 2026-12-18 · msg.credit
  // https://platform.claude.com/docs/en/build-with-claude/fallback-credit
  yield* cases(
    "credit/refusal-no-token",
    creditCap,
    content(
      input,
      [],
      { control: "no-output" },
      {
        stop: "refusal",
        complete: { stop_details: absent },
        delta: { stop_details: absent },
        usage: bill(128, 0),
        startUsage: bill(128, 0),
      },
    ),
    credit,
  );
}

function* manualCreditBestEffort(): Plan {
  for (const reason of [
    "body_mismatch",
    "continuation_excluded",
    "continuation_only",
    "expired",
    "invalid_target_model",
    "not_enabled",
    "reprice_unavailable",
    "temporarily_unavailable",
    "variant_fields_present",
    "wrong_organization",
    "wrong_platform",
    "wrong_workspace",
  ]) {
    const request = body(
      {
        system,
        fallback_credit_token: { mode: "best_effort", token },
        ...(reason === "variant_fields_present"
          ? { cache_control: { type: "ephemeral" } }
          : {}),
      },
      opus,
    );
    const fallback_credit = {
      status: {
        type: "not_applied",
        reason,
        ...(reason === "variant_fields_present"
          ? { remove_to_redeem: ["cache_control"] }
          : {}),
      },
    };
    // Sources checked 2026-12-18 · msg.credit
    // https://platform.claude.com/docs/en/build-with-claude/fallback-credit
    yield* cases(
      "credit/best-effort/" + reason,
      creditCap,
      plain(request, {
        usage: bill(301, 19, { fallback_credit }),
        deltaUsage: { output_tokens: 19, fallback_credit },
      }),
      credit,
      "The provider reports an unsuccessful reprice. The message itself completed successfully.",
    );
  }
  // Sources checked 2026-12-18 · msg.credit
  // https://platform.claude.com/docs/en/build-with-claude/fallback-credit
  yield* failure(
    "credit/no-object-on-old",
    creditCap,
    body({ fallback_credit_token: { token } }, opus),
    "Use a bare token.",
    beta("fallback-credit-2026-06-01"),
  );
  for (const k of ["expired", "changed", "short", "long"]) {
    const value = k === "short" ? "" : k === "long" ? "A".repeat(2049) : token;
    // Sources checked 2026-12-18 · msg.credit
    // https://platform.claude.com/docs/en/build-with-claude/fallback-credit
    yield* failure(
      "credit/strict-" + k,
      creditCap,
      body(
        {
          fallback_credit_token: { token: value, mode: "strict" },
          ...(k === "changed" ? { system: "Changed prompt" } : {}),
        },
        opus,
      ),
      "Credit redemption failed.",
      credit,
    );
  }
  // Sources checked 2026-12-18 · msg.credit
  // https://platform.claude.com/docs/en/build-with-claude/fallback-credit
  yield* failure(
    "credit/best-effort-blank",
    creditCap,
    body(
      {
        fallback_credit_token: { mode: "best_effort", token: "" },
      },
      opus,
    ),
    "A token must be nonempty.",
    credit,
  );
}

export function* fallback(): Plan {
  yield* nativeFallback();
  yield* unsafeBoundary();
  yield* manualCredit();
}
