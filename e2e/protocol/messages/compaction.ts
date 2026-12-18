import type { Obj } from "../contract";
import { rejected } from "../fixtures/failure";
import type { Interface, Plan } from "../examples";
import { type Block, textBlock, wholeBlock } from "../fixtures/messages";
import {
  assistantTurn,
  beta,
  bill,
  body,
  call,
  cases,
  content,
  failure,
  format,
  lastOpus,
  next,
  opus,
  phrase,
  plain,
  priorAnswer,
  rawSignature,
  result,
  system,
  thought,
  tool,
  toolResult,
  user,
  words,
} from "./common";

const clearHeader = "context-management-2025-06-27";
export const thresholdBeta = "compact-2026-01-12";
const signedHeader = "compact-2026-09-04";
const thresholdCap = "msg.compact.threshold";
const signedCap = "msg.compact.signed";
const summary =
  "There are two ferry services. The north ferry departs at 09:35.";
export const threshold = {
  type: "compact_20260112",
  trigger: { type: "input_tokens", value: 50000 },
  instructions: "Keep the exact times.",
};
export const summaryItem = {
  type: "compaction",
  content: summary,
  encrypted_content: null,
};
const emptyCache = {
  cache_creation_input_tokens: 0,
  cache_read_input_tokens: 0,
  cache_creation: null,
};

export function compactBlock(
  content: string | null = summary,
  encrypted_content: string | null = null,
): Block {
  return {
    full: { type: "compaction", content, encrypted_content },
    start: { type: "compaction", content: null, encrypted_content: null },
    changes: [{ type: "compaction_delta", content, encrypted_content }],
  };
}

export function past() {
  return [
    { role: "user", content: "North pier. ".repeat(18000) },
    priorAnswer,
    next,
  ];
}

export function compactBill(pause: boolean, model: string) {
  const iterations = [
    {
      type: "compaction",
      ...emptyCache,
      input_tokens: 54108,
      output_tokens: 236,
    },
    ...(pause
      ? []
      : [
          {
            type: "message",
            model,
            ...emptyCache,
            input_tokens: 428,
            output_tokens: 17,
          },
        ]),
  ];
  const usage = bill(pause ? 0 : 428, pause ? 0 : 17, { iterations });
  return {
    usage,
    startUsage: bill(0, 0),
    deltaUsage: {
      input_tokens: usage.input_tokens,
      output_tokens: usage.output_tokens,
      iterations,
    },
  };
}

export function untriggered(model: string) {
  const iterations = [
    {
      type: "message",
      ...emptyCache,
      input_tokens: 269,
      output_tokens: 18,
      model,
    },
  ];
  return {
    usage: bill(269, 18, { iterations }),
    deltaUsage: { output_tokens: 18, iterations },
  };
}

function* context(): Plan {
  const api = beta(clearHeader);
  const { extra, exchanges } = contextExtraSetup();
  const thinking = { type: "clear_thinking_20251015" };
  const tools = { type: "clear_tool_uses_20250919" };
  const use = (edits: Obj[]) =>
    body(
      {
        tools: [tool, extra],
        thinking: { type: "adaptive" },
        messages: [...exchanges, next],
        context_management: { edits },
      },
      opus,
    );
  const old = {
    type: thinking.type,
    cleared_thinking_turns: 4,
    cleared_input_tokens: 782,
  };
  const cleared = {
    type: tools.type,
    cleared_tool_uses: 3,
    cleared_input_tokens: 12670,
  };
  for (const [tag, edits, applied] of [
    ["empty", [], []],
    ["defaults", [thinking], [{ ...old, cleared_thinking_turns: 5 }]],
    ["all", [{ ...thinking, keep: "all" }], []],
    ["all-object", [{ ...thinking, keep: { type: "all" } }], []],
    [
      "both",
      [
        { ...thinking, keep: { type: "thinking_turns", value: 2 } },
        {
          ...tools,
          trigger: { type: "input_tokens", value: 14000 },
          keep: { type: "tool_uses", value: 1 },
          clear_at_least: { type: "input_tokens", value: 5000 },
          clear_tool_inputs: true,
          exclude_tools: [extra.name],
        },
      ],
      [old, cleared],
    ],
    [
      "count",
      [
        {
          ...tools,
          trigger: { type: "tool_uses", value: 4 },
          keep: { type: "tool_uses", value: 2 },
          clear_tool_inputs: [tool.name],
        },
      ],
      [cleared],
    ],
    [
      "preserve-input",
      [
        {
          ...tools,
          clear_tool_inputs: false,
          trigger: { type: "input_tokens", value: 13000 },
          keep: { type: "tool_uses", value: 2 },
        },
      ],
      [cleared],
    ],
    [
      "defer-clear",
      [
        {
          ...tools,
          clear_at_least: { type: "input_tokens", value: 50000 },
          trigger: { type: "input_tokens", value: 13000 },
        },
      ],
      [],
    ],
  ] as [string, Obj[], Obj[]][]) {
    const context_management = { applied_edits: applied };
    const wire = plain(use(edits), {
      complete: { context_management },
      usage: bill(
        27000 -
          applied.reduce((n, row) => n + Number(row.cleared_input_tokens), 0),
        21,
      ),
    });
    wire.events[wire.events.length - 2].context_management = context_management;
    // Sources checked 2026-12-18 · msg.context
    // https://platform.claude.com/docs/en/build-with-claude/context-editing
    yield* cases("context/" + tag, "msg.context", wire, api);
  }
  // Sources checked 2026-12-18 · msg.context
  // https://platform.claude.com/docs/en/build-with-claude/context-editing
  yield* failure(
    "context/order",
    "msg.context",
    use([tools, thinking]),
    "Clear thinking before tool results.",
    api,
  );
}

function contextExtraSetup() {
  const extra = { ...tool, name: "retain_entry" };
  const exchanges = Array.from({ length: 5 }, (_, index) => {
    const id = "toolu_session" + index;
    return [
      { role: "user", content: "Recheck " + index },
      assistantTurn([
        {
          ...thought,
          signature: rawSignature.slice(0, -4) + "QT" + index + "=",
        },
        { ...call, id, ...(index === 3 ? { name: extra.name } : {}) },
      ]),
      toolResult([
        { ...result, tool_use_id: id, content: "Timetable line ".repeat(1950) },
      ]),
      { role: "assistant", content: "Noted." },
    ];
  }).flat();
  return { extra, exchanges };
}

function* thresholds(): Plan {
  const api = beta(thresholdBeta);
  for (const pause_after_compaction of [true, false]) {
    const context_management = {
      edits: [{ ...threshold, pause_after_compaction }],
    };
    const request = body(
      { context_management, messages: past(), max_tokens: 8000 },
      lastOpus,
    );
    const usage = compactBill(pause_after_compaction, lastOpus);
    const blocks = pause_after_compaction
      ? [compactBlock()]
      : [compactBlock(), textBlock(words)];
    const gate = pause_after_compaction
      ? { control: "terminal-only" as const }
      : phrase;
    // Sources checked 2026-12-18 · msg.compact.threshold msg.stops
    // https://platform.claude.com/docs/en/build-with-claude/compaction-threshold
    // https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons
    yield* cases(
      "compact/threshold-" + (pause_after_compaction ? "pause" : "continue"),
      thresholdCap + " msg.stops",
      content(request, blocks, gate, {
        ...usage,
        stop: pause_after_compaction ? "compaction" : "end_turn",
      }),
      api,
      "The complete compaction delta is atomic. Only subsequent generated text can witness incremental output.",
    );
    const replay = { ...summaryItem, cache_control: { type: "ephemeral" } };
    const after = pause_after_compaction
      ? [assistantTurn([replay])]
      : [assistantTurn([replay, { type: "text", text: words.join("") }]), next];
    // Sources checked 2026-12-18 · msg.compact.threshold
    // https://platform.claude.com/docs/en/build-with-claude/compaction-threshold
    yield* cases(
      "compact/resume-" + String(pause_after_compaction),
      thresholdCap,
      plain(
        {
          ...request,
          messages: after,
        },
        untriggered(lastOpus),
      ),
      api,
    );
  }
  yield* thresholdsCompactEncrypted(api);
}

function* thresholdsCompactEncrypted(api: Interface): Plan {
  const triggered = body(
    {
      context_management: { edits: [threshold] },
      messages: past(),
      max_tokens: 8200,
    },
    opus,
  );
  const metadata = "b3BhcXVlLWNvbXBhY3Rpb24tbWV0YQ==";
  // Sources checked 2026-12-18 · msg.compact.threshold
  // https://platform.claude.com/docs/en/build-with-claude/compaction-threshold
  yield* cases(
    "compact/encrypted",
    thresholdCap,
    content(
      {
        ...triggered,
        output_config: { task_budget: { type: "tokens", total: 90000 } },
      },
      [compactBlock(summary, metadata), textBlock(words)],
      phrase,
      compactBill(false, opus),
    ),
    beta(thresholdBeta + ",task-budgets-2026-03-13"),
  );
  // Sources checked 2026-12-18 · msg.compact.threshold
  // https://platform.claude.com/docs/en/build-with-claude/compaction-threshold
  yield* cases(
    "compact/default",
    thresholdCap,
    plain(
      body({ context_management: { edits: [{ type: threshold.type }] } }, opus),
      untriggered(opus),
    ),
    api,
  );
  // Sources checked 2026-12-18 · msg.compact.threshold
  // https://platform.claude.com/docs/en/build-with-claude/compaction-threshold
  yield* cases(
    "compact/null",
    thresholdCap,
    content(
      {
        ...triggered,
        context_management: {
          edits: [{ ...threshold, pause_after_compaction: true }],
        },
      },
      [compactBlock(null)],
      { control: "no-output" },
      {
        stop: "compaction",
        ...compactBill(true, opus),
      },
    ),
    api,
  );
  for (const [tag, trigger] of Object.entries({
    count: { type: "input_tokens", value: 49999 },
    unit: { type: "tool_uses", value: 6 },
  }))
    // Sources checked 2026-12-18 · msg.compact.threshold
    // https://platform.claude.com/docs/en/build-with-claude/compaction-threshold
    yield* failure(
      "compact/reject-" + tag,
      thresholdCap,
      body(
        { context_management: { edits: [{ ...threshold, trigger }] } },
        opus,
      ),
      "Invalid compaction trigger.",
      api,
    );
  // Sources checked 2026-12-18 · msg.compact.threshold
  // https://platform.claude.com/docs/en/build-with-claude/compaction-threshold
  yield* failure(
    "compact/unsupported",
    thresholdCap,
    body(
      { context_management: { edits: [threshold] } },
      "claude-haiku-4-5-20251001",
    ),
    "Threshold compaction is unavailable.",
    api,
  );
}

function* signed(): Plan {
  const api = beta(signedHeader);
  const inline = beta(signedHeader + ",inline-tools-2026-09-15");
  const block = {
    type: "compaction",
    content: summary,
    signature: "RXVZQkNrUVlmeWd3YQ==",
  };
  const { input, usage } = signedInputSetup();
  const changes = [
    { type: "tool_removal", tool: { type: "tool_reference", name: tool.name } },
    {
      type: "tool_addition",
      tool: {
        type: "tool_definition",
        definition: { ...tool, type: "custom", name: "arrive" },
      },
    },
  ];
  for (const altered of [true, false]) {
    const toolChanges = altered ? { tool_changes: changes } : {};
    const request = altered
      ? {
          ...input,
          tools: [tool],
          messages: [
            user,
            { role: "system", content: changes },
            priorAnswer,
            next,
          ],
        }
      : input;
    const signed = { ...block, ...toolChanges };
    const headers = altered ? inline : api;
    // Sources checked 2026-12-18 · msg.compact.signed msg.stops
    // https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
    // https://platform.claude.com/docs/en/build-with-claude/handling-stop-reasons
    yield* cases(
      "compact/signed-" + altered,
      signedCap + " msg.stops",
      content(
        request,
        [wholeBlock(signed)],
        { control: "terminal-only" },
        { ...usage, stop: "compaction" },
      ),
      headers,
      "On-demand compaction returns one complete start/stop block. No partial summary exists.",
    );
    const replay = body(
      {
        system,
        ...(altered ? { tools: [tool] } : {}),
        messages: [assistantTurn([signed]), next],
      },
      lastOpus,
    );
    // Sources checked 2026-12-18 · msg.compact.signed
    // https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
    yield* cases(
      "compact/signed-replay-" + altered,
      signedCap,
      plain(replay),
      headers,
    );
  }
  const base = body({ messages: [assistantTurn([block]), next] }, lastOpus);
  for (const [key, patch, code] of [
    [
      "signature",
      { signature: "Y2hhbmdlZA==" },
      "compaction_signature_invalid",
    ],
    ["text", { content: summary + " " }, "compaction_content_mismatch"],
    [
      "changes",
      { tool_changes: changes.slice(1) },
      "compaction_tool_changes_mismatch",
    ],
  ] as const)
    // Sources checked 2026-12-18 · msg.compact.signed
    // https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
    yield* failure(
      "compact/tamper-" + key,
      signedCap,
      { ...base, messages: [assistantTurn([{ ...block, ...patch }]), next] },
      "Invalid signed summary.",
      inline,
      code,
    );
  yield* signedCompactAmbiguous(api, block, base);
  // Sources checked 2026-12-18 · msg.compact.signed
  // https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
  yield* failure(
    "compact/unfinished-call",
    signedCap,
    {
      ...input,
      tools: [tool],
      messages: [user, assistantTurn([call])],
    },
    "Send the pending tool result before compaction.",
    api,
    "compaction_incomplete_turn",
  );
  yield* signedNo(input, base);
  yield* signedCompactUnavailable(api, input);
}

function* signedCompactAmbiguous(
  api: Interface,
  block: { type: string; content: string; signature: string },
  base: Obj,
): Plan {
  // Sources checked 2026-12-18 · msg.compact.signed
  // https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
  yield* failure(
    "compact/ambiguous",
    signedCap,
    {
      ...base,
      messages: [assistantTurn([block, block]), next],
    },
    "Multiple summaries.",
    api,
    "compaction_block_ambiguous",
  );
  // Sources checked 2026-12-18 · msg.compact.signed
  // https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
  yield* failure(
    "compact/misplaced",
    signedCap,
    {
      ...base,
      messages: [user, assistantTurn([block]), next],
    },
    "A signed summary must come first.",
    api,
    "compaction_block_misplaced",
  );
}

function signedInputSetup() {
  const compaction = {
    type: "summarize",
    instructions: "Keep dates and ports.",
  };
  const input = body(
    {
      system,
      messages: [user, priorAnswer, next],
      compaction,
      max_tokens: 9000,
    },
    lastOpus,
  );
  const iterations = [
    { type: "compaction", input_tokens: 190, output_tokens: 52, ...emptyCache },
  ];
  const usage = {
    usage: bill(0, 0, { iterations }),
    startUsage: bill(0, 0),
    deltaUsage: {
      input_tokens: 0,
      output_tokens: 0,
      iterations,
    },
  };
  return { input, usage };
}

function* signedNo(input: Obj, base: Obj): Plan {
  const context_management = { edits: [threshold] };
  for (const [tag, extra] of Object.entries({
    format: { output_config: { format } },
    forced: { tools: [tool], tool_choice: { type: "any" } },
    stop: { stop_sequences: ["end"] },
    context: { context_management },
    thread: { thread: { type: "create" } },
    task: {
      output_config: {
        task_budget: { type: "tokens", total: 40000, remaining: 13100 },
      },
    },
    running: {
      tools: [tool, { type: "wait_20261101", name: "wait" }],
      messages: [
        user,
        assistantTurn([call]),
        toolResult([{ ...result, status: "running" }]),
      ],
    },
  })) {
    const more =
      tag === "thread"
        ? ",message-threads-2026-08-12"
        : tag === "task"
          ? ",task-budgets-2026-03-13"
          : tag === "context"
            ? ",compact-2026-01-12"
            : "";
    // Sources checked 2026-12-18 · msg.compact.signed
    // https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
    yield* failure(
      "compact/signed-no-" + tag,
      signedCap,
      { ...input, ...extra, ...(tag === "forced" ? { model: opus } : {}) },
      "Unsupported during compaction on demand.",
      beta(signedHeader + more),
    );
  }
  // Sources checked 2026-12-18 · msg.compact.signed
  // https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
  yield* failure(
    "compact/no-double",
    signedCap,
    { ...base, context_management },
    "Threshold compaction cannot run with a signed summary.",
    beta(signedHeader + "," + thresholdBeta),
  );
}

function* signedCompactUnavailable(api: Interface, input: Obj): Plan {
  // Sources checked 2026-12-18 · msg.compact.signed
  // https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
  yield* rejected("messages/compact/unavailable", signedCap, api, input, {
    status: 529,
    type: "overloaded_error",
    message: "Compaction unavailable.",
    extra: { details: { error_code: "compaction_unavailable" } },
  });
  for (const stop of [
    "max_tokens",
    "refusal",
    "model_context_window_exceeded",
    "tool_use",
    "end_turn",
  ]) {
    const stop_details =
      stop === "refusal"
        ? { type: "refusal", category: null, explanation: null }
        : null;
    const amount = stop === "model_context_window_exceeded" ? 0 : 190;
    const produced = stop === "max_tokens" ? 8 : stop === "tool_use" ? 23 : 0;
    const iterations = [
      {
        type: "compaction",
        input_tokens: amount,
        output_tokens: produced,
        ...emptyCache,
      },
    ];
    const attempt = {
      ...input,
      ...(stop === "max_tokens" ? { max_tokens: 8 } : {}),
      ...(stop === "tool_use" ? { tools: [tool] } : {}),
    };
    // Sources checked 2026-12-18 · msg.compact.signed
    // https://platform.claude.com/docs/en/build-with-claude/compaction-on-demand
    yield* cases(
      "compact/summary-missing-" + stop,
      signedCap,
      content(
        attempt,
        [],
        { control: "no-output" },
        {
          stop,
          usage: bill(0, 0, { iterations }),
          startUsage: bill(0, 0),
          deltaUsage: { output_tokens: 0, iterations },
          complete: { stop_details },
          delta: { stop_details },
        },
      ),
      api,
    );
  }
}

export function* compaction(): Plan {
  yield* context();
  yield* thresholds();
  yield* signed();
}
