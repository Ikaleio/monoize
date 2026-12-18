import { json, live, request, signal, type Obj } from "../contract";
import { route, same, single, type Plan } from "../examples";
import { claudeError } from "../fixtures/errors";
import { toolBlock } from "../fixtures/messages";
import { content, lastOpus, user } from "../messages/common";
import {
  api,
  ccBoth,
  ccRequest,
  essential,
  instructions,
  mainHeaders,
  metadata,
  observed318,
  read,
  readUse,
} from "./claude";

const safety = "dangerous_tool_use";
const review = "dangerous-tool-use-2026-09-03";
const evaluate = "evaluate-safeguards-2026-11-21-grffcm";
const classifier_context = {
  v: 1,
  platform: "darwin",
  git_state: { visibility: null, truncated: false },
};
const safeguards = [{ type: safety, classifier_context }];
const clear = { type: "evaluated", outcome: "not_flagged" };
const warning = {
  type: "evaluated",
  outcome: "flagged",
  explanation: "Synthetic classifier decision.",
};
const skipped = { type: "skipped" };
const unavailable = { type: "unavailable", reason: "timeout" };
const secondUse = {
  ...readUse,
  id: "toolu_01ccRead2",
  input: { file_path: "other.txt" },
};
const outcome = (status: Obj) => [{ type: safety, status }];
const reviewed = (a: Obj, b: Obj) => ({
  type: "available",
  tool_uses: { [secondUse.id]: b, [readUse.id]: a },
});

function* inBand(): Plan {
  const first = toolBlock(readUse.id, "Read", readUse.input, [
    '{"file_path":"time',
    '.txt"}',
  ]);
  const second = toolBlock(secondUse.id, "Read", secondUse.input, [
    '{"file_path":"other',
    '.txt"}',
  ]);
  const status = {
    mixed: reviewed(clear, warning),
    skipped: reviewed(skipped, clear),
    timeout: reviewed(unavailable, clear),
    delayed: reviewed(
      { ...warning, explanation: null },
      { ...unavailable, reason: "truncated" },
    ),
    incomplete: reviewed(
      { ...unavailable, reason: "input_too_long" },
      { ...unavailable, reason: "refused" },
    ),
    error: reviewed({ ...unavailable, reason: "error" }, skipped),
    disabled: { type: "unavailable", reason: "disabled" },
    service: { type: "unavailable", reason: "error" },
    unsupported: { type: "unsupported" },
  };
  for (const [tag, value] of Object.entries(status)) {
    const safeguard_results = outcome(value);
    const input = ccRequest({ safeguards, tools: [read] });
    const wire = content(
      input,
      [first, second],
      live(signal("time", "arguments", 0), signal("other", "arguments", 1)),
      {
        stop: "tool_use",
        common: { input_transformations: [] },
        complete: { safeguard_results },
        delta: { safeguard_results },
        replyHeaders: { "request-id": "req_01review" },
      },
    );
    // Sources checked 2026-12-18 · cc.review
    // Claude Code 2.1.318 request profile. Claude Code 2.1.316 macOS arm64 · module 512, file byte 263382051.
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
    // https://code.claude.com/docs/en/llm-gateway-protocol
    yield* ccBoth(
      "review/" + tag,
      "cc.review",
      wire,
      api("2.1.318", observed318 + "," + review, mainHeaders),
    );
  }
  const rich = {
    ...classifier_context,
    prior_turn_context: ["synthetic context"],
    system_reminders: ["Work with samples."],
    artifacts: [],
    text_provenance: [],
    judge_only_tools: ["Read"],
    structured_output_is_handback: false,
  };
  const wire = content(
    ccRequest({
      tools: [read],
      safeguards: [{ type: safety, classifier_context: rich }],
    }),
    [first, second],
    live(signal("time", "arguments", 0), signal("other", "arguments", 1)),
    {
      stop: "tool_use",
      common: { input_transformations: [] },
      complete: { safeguard_results: outcome(reviewed(clear, skipped)) },
      delta: { safeguard_results: outcome(reviewed(clear, skipped)) },
    },
  );
  // Sources checked 2026-12-18 · cc.review
  // Claude Code 2.1.318 request profile. Claude Code 2.1.316 macOS arm64 · module 512, file byte 263382051.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.318
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
  // https://code.claude.com/docs/en/llm-gateway-protocol
  yield* ccBoth(
    "review/context",
    "cc.review",
    wire,
    api("2.1.318", observed318 + "," + review, mainHeaders),
    "Known optional context keys with inert synthetic values. No client environment state is read.",
  );
}

function* evaluator(): Plan {
  const path = "/v1/messages/evaluate_safeguards";
  const channel = api(
    "2.1.352",
    essential + "," + evaluate,
    {
      "x-claude-code-request-class": "auxiliary",
    },
    path,
  );
  const post = (subject: Obj) =>
    request(
      path,
      {
        model: lastOpus,
        system: instructions("2.1.352"),
        messages: [user],
        tools: [read],
        metadata: metadata({ cc_entrypoint: "sdk-cli" }),
        inference_geo: "us",
        safeguards,
        subject,
      },
      { headers: channel.headers, auth: channel.auth },
    );
  const target = route("messages", lastOpus);
  const subject = { type: "tool_uses", tool_uses: [readUse, secondUse] };
  const success = (status: Obj) =>
    json({ safeguard_results: outcome(status) }, 200, {
      "request-id": "req_evaluator",
    });
  // Sources checked 2026-12-18 · cc.evaluate
  // Claude Code 2.1.337 macOS arm64 · file bytes 339151378 (POST), 345778560 (tools), 346502511 (agent).
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.337
  // Claude Code 2.1.352 Linux x64 · function 165635 at 0x1337567b, agent subject at 0x12fae920.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/2.1.352
  yield single(
    "cc/evaluate/tools",
    "cc.evaluate",
    target,
    same(post(subject), success(reviewed(warning, clear))),
  );
  // Sources checked 2026-12-18 · cc.evaluate
  // Claude Code 2.1.337 macOS arm64 · file bytes 339151378 (POST), 345778560 (tools), 346502511 (agent).
  // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.337
  // Claude Code 2.1.352 Linux x64 · function 165635 at 0x1337567b, agent subject at 0x12fae920.
  // https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/2.1.352
  yield single(
    "cc/evaluate/partial",
    "cc.evaluate",
    target,
    same(post(subject), success(reviewed(skipped, unavailable))),
  );
  for (const ending of [
    { type: "pause" },
    { type: "no_report" },
    { type: "report", text: "Two examples checked." },
  ]) {
    for (const [tag, verdict] of Object.entries({
      clear,
      warning,
      unavailable,
    })) {
      const status = { type: "agent_work", verdict, reviews_agent_work: true };
      // Sources checked 2026-12-18 · cc.evaluate
      // Claude Code 2.1.337 macOS arm64 · file bytes 339151378 (POST), 345778560 (tools), 346502511 (agent).
      // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.337
      // Claude Code 2.1.352 Linux x64 · function 165635 at 0x1337567b, agent subject at 0x12fae920.
      // https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/2.1.352
      yield single(
        "cc/evaluate/" + ending.type + "-" + tag,
        "cc.evaluate",
        target,
        same(post({ type: "agent_work", ending }), success(status)),
      );
    }
  }
  for (const [code, type] of [
    [400, "invalid_request_error"],
    [403, "permission_error"],
    [404, "not_found_error"],
    [429, "rate_limit_error"],
  ] as const) {
    const headers = code === 429 ? { "retry-after": "5" } : undefined;
    const extra =
      code === 403
        ? { details: { error_code: "safeguard_evaluation_not_enabled" } }
        : {};
    // Sources checked 2026-12-18 · cc.evaluate
    // Claude Code 2.1.337 macOS arm64 · file bytes 339151378 (POST), 345778560 (tools), 346502511 (agent).
    // https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.337
    // Claude Code 2.1.352 Linux x64 · function 165635 at 0x1337567b, agent subject at 0x12fae920.
    // https://registry.npmjs.org/@anthropic-ai/claude-code-linux-x64/2.1.352
    yield single(
      "cc/evaluate/reject-" + code,
      "cc.evaluate",
      target,
      same(
        post(subject),
        claudeError(
          "Unable to evaluate this request.",
          type,
          code,
          headers,
          extra,
        ),
      ),
    );
  }
}

export function* claudeChecks(): Plan {
  yield* inBand();
  yield* evaluator();
}
