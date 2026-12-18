import { live, signal, type Obj } from "../contract";
import type { Generation, Plan } from "../examples";
import {
  textBlock,
  thoughtBlock,
  toolBlock,
  wholeBlock,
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
  lastOpus,
  lastSonnet,
  legacy,
  next,
  oldSonnet,
  opus,
  phrase,
  plain,
  rawSignature,
  redacted,
  signedHistory,
  sonnet,
  thought,
  tool,
  toolGate,
  toolHistory,
  toolInput,
  toolResult,
  user,
  words,
} from "./common";

const enabled = { type: "enabled", budget_tokens: 1024 };
const disabled = { type: "disabled" };
const adaptive = { type: "adaptive" };
const between = { type: "between_tools" };
const withSummary = { ...adaptive, display: "summarized" };
const older = [
  oldSonnet,
  "claude-opus-4-5-20251101",
  "claude-haiku-4-5-20251001",
];
const transition = [sonnet, "claude-opus-4-6", "claude-mythos-preview"];
const manualDisabled = ["claude-opus-4-7", opus];
const mandatory = [
  "claude-fable-5",
  "claude-fable-5-1",
  "claude-fable-5-2",
  "claude-mythos-5",
  "claude-mythos-5-1",
  "claude-mythos-5-2",
  lastOpus,
];
const limited = ["claude-opus-5", "claude-haiku-5-5"];
const optional = "claude-sonnet-5";
const effortLevels = ["low", "medium", "high", "xhigh", "max"];
const notes = {
  legacy: "msg.think.legacy",
  transition: "msg.think.transition",
  adaptive: "msg.think.adaptive",
  always: "msg.think.always",
  effort: "msg.think.effort",
  between: "msg.think.between",
  display: "msg.think.display",
  invalid: "msg.think.invalid",
  binding: "msg.think.binding",
  task: "msg.think.task",
};

function withThinking(
  input: Obj,
  display: "omitted" | "summarized" = "summarized",
  extra: Obj = {},
): Generation {
  const show = display !== "omitted";
  const plan = thoughtBlock(
    show ? ["Compare", " departures."] : [""],
    rawSignature,
  );
  const details = {
    output_tokens: 96,
    output_tokens_details: { thinking_tokens: 78 },
  };
  return content(
    input,
    [plan, textBlock(words)],
    show ? live(signal("Compare", "reasoning", 0), "next ferry") : phrase,
    {
      common: extra,
      usage: bill(127, 96, details),
      deltaUsage: details,
    },
  );
}

function* profiles(): Plan {
  for (const model of older) {
    const prefix = "thinking/" + model;
    const note =
      model === oldSonnet
        ? "Historical Sonnet 4.5 profile before 2026-11-30."
        : undefined;
    // Sources checked 2026-12-18 · msg.think.legacy
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* cases(
      prefix + "/manual",
      notes.legacy,
      withThinking(body({ thinking: enabled }, model)),
      legacy,
      note,
    );
    // Sources checked 2026-12-18 · msg.think.legacy
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* cases(
      prefix + "/off",
      notes.legacy,
      plain(body({ thinking: disabled }, model)),
      legacy,
      note,
    );
    // Sources checked 2026-12-18 · msg.think.legacy
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* failure(
      prefix + "/unsupported",
      notes.legacy,
      body({ thinking: adaptive }, model),
      "This model requires a manual thinking budget.",
      legacy,
    );
    for (const budget_tokens of [0, 1023, 4096, 4097])
      // Sources checked 2026-12-18 · msg.think.legacy
      // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
      yield* failure(
        prefix + "/budget-" + budget_tokens,
        notes.legacy,
        body({ thinking: { type: "enabled", budget_tokens } }, model),
        "Invalid manual thinking budget.",
        legacy,
      );
  }
  for (const effort of effortLevels) {
    const request = body(
      { output_config: { effort }, thinking: enabled },
      older[1],
    );
    if (effort === "max" || effort === "xhigh")
      // Sources checked 2026-12-18 · msg.think.effort
      // https://platform.claude.com/docs/en/build-with-claude/effort
      // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
      yield* failure(
        "thinking/legacy-effort/" + effort,
        notes.effort,
        request,
        "Unsupported manual effort.",
        legacy,
      );
    else
      // Sources checked 2026-12-18 · msg.think.effort
      // https://platform.claude.com/docs/en/build-with-claude/effort
      // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
      yield* cases(
        "thinking/legacy-effort/" + effort,
        notes.effort,
        withThinking(request),
        legacy,
      );
  }
  // Sources checked 2026-12-18 · msg.think.effort
  // https://platform.claude.com/docs/en/build-with-claude/effort
  // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
  yield* failure(
    "thinking/legacy-effort/haiku",
    notes.effort,
    body({ output_config: { effort: "high" }, thinking: enabled }, older[2]),
    "This model has no effort parameter.",
    legacy,
  );
  yield* profilesAdaptive();

  for (const model of manualDisabled) {
    const prefix = "thinking/" + model;
    // Sources checked 2026-12-18 · msg.think.adaptive
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* cases(prefix + "/default", notes.adaptive, plain(body({}, model)));
    // Sources checked 2026-12-18 · msg.think.adaptive
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* cases(
      prefix + "/adaptive",
      notes.adaptive,
      withThinking(body({ thinking: withSummary }, model)),
    );
    // Sources checked 2026-12-18 · msg.think.adaptive
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* cases(
      prefix + "/off",
      notes.adaptive,
      plain(body({ thinking: disabled }, model)),
    );
    // Sources checked 2026-12-18 · msg.think.adaptive
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* failure(
      prefix + "/manual",
      notes.adaptive,
      body({ thinking: enabled }, model),
      "Use adaptive thinking.",
    );
  }
  yield* profilesDefault();
}

function* profilesAdaptive(): Plan {
  const interleaved = beta("interleaved-thinking-2025-05-14");
  for (const model of transition) {
    const preview = model === "claude-mythos-preview";
    const prefix = "thinking/" + model;
    // Sources checked 2026-12-18 · msg.think.transition
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* cases(
      prefix + "/adaptive",
      notes.transition,
      withThinking(body({ thinking: withSummary }, model)),
    );
    // Sources checked 2026-12-18 · msg.think.transition
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* cases(
      prefix + "/manual",
      notes.transition,
      withThinking(
        body(
          {
            thinking: {
              ...enabled,
              display: "summarized",
            },
          },
          model,
        ),
      ),
    );
    const defaults = body({}, model);
    // Sources checked 2026-12-18 · msg.think.transition
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* cases(
      prefix + "/default",
      notes.transition,
      preview ? withThinking(defaults, "omitted") : plain(defaults),
    );
    if (preview)
      // Sources checked 2026-12-18 · msg.think.transition
      // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
      yield* failure(
        prefix + "/off",
        notes.transition,
        body({ thinking: disabled }, model),
        "Cannot disable thinking on Mythos Preview.",
      );
    else
      // Sources checked 2026-12-18 · msg.think.transition
      // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
      yield* cases(
        prefix + "/off",
        notes.transition,
        plain(body({ thinking: disabled }, model)),
      );
  }
  const above = {
    tools: [tool],
    max_tokens: 1536,
    thinking: { type: "enabled", budget_tokens: 3072 },
  };
  const lookup = toolBlock(call.id, call.name, call.input, toolInput);
  const input = body(above, sonnet);
  // Sources checked 2026-12-18 · msg.think.transition
  // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
  yield* cases(
    "thinking/interleaved/sonnet",
    notes.transition,
    content(
      input,
      [thoughtBlock(["Check", " the harbor."], rawSignature), lookup],
      toolGate,
      {
        stop: "tool_use",
        usage: bill(206, 102, {
          output_tokens_details: { thinking_tokens: 87 },
        }),
        deltaUsage: {
          output_tokens: 102,
          output_tokens_details: { thinking_tokens: 87 },
        },
      },
    ),
    interleaved,
  );
  // Sources checked 2026-12-18 · msg.think.transition
  // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
  yield* failure(
    "thinking/interleaved/opus",
    notes.transition,
    body(above, "claude-opus-4-6"),
    "The manual budget must be below max_tokens.",
    interleaved,
  );
  // Sources checked 2026-12-18 · msg.think.transition
  // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
  yield* failure(
    "thinking/interleaved/no-beta",
    notes.transition,
    input,
    "The budget exceeds max_tokens.",
  );
}

function* profilesDefault(): Plan {
  for (const model of [...mandatory, ...limited, optional, lastSonnet]) {
    const prefix = "thinking/" + model;
    const cap =
      model === lastSonnet
        ? notes.between
        : mandatory.includes(model)
          ? notes.always
          : notes.effort;
    // Sources checked 2026-12-18 · msg.think.between msg.think.always msg.think.effort
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    // https://platform.claude.com/docs/en/build-with-claude/effort
    yield* cases(
      prefix + "/default",
      cap,
      withThinking(body({}, model), "omitted"),
    );
    // Sources checked 2026-12-18 · msg.think.between msg.think.always msg.think.effort
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    // https://platform.claude.com/docs/en/build-with-claude/effort
    yield* cases(
      prefix + "/adaptive",
      cap,
      withThinking(body({ thinking: adaptive }, model), "omitted"),
    );
    // Sources checked 2026-12-18 · msg.think.between msg.think.always msg.think.effort
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    // https://platform.claude.com/docs/en/build-with-claude/effort
    yield* failure(
      prefix + "/manual",
      cap,
      body({ thinking: enabled }, model),
      "Manual budgets are not supported.",
    );
    if (mandatory.includes(model) || model === lastSonnet)
      // Sources checked 2026-12-18 · msg.think.between msg.think.always msg.think.effort
      // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
      // https://platform.claude.com/docs/en/build-with-claude/effort
      yield* failure(
        prefix + "/disable",
        cap,
        body({ thinking: disabled }, model),
        "Thinking cannot be disabled.",
      );
    else
      for (const effort of effortLevels) {
        const hidden = body(
          { thinking: disabled, output_config: { effort } },
          model,
        );
        if (model !== optional && ["max", "xhigh"].includes(effort))
          // Sources checked 2026-12-18 · msg.think.between msg.think.always msg.think.effort
          // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
          // https://platform.claude.com/docs/en/build-with-claude/effort
          yield* failure(
            prefix + "/disabled-" + effort,
            cap,
            hidden,
            "Lower effort before disabling thinking.",
          );
        else
          // Sources checked 2026-12-18 · msg.think.between msg.think.always msg.think.effort
          // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
          // https://platform.claude.com/docs/en/build-with-claude/effort
          yield* cases(prefix + "/disabled-" + effort, cap, plain(hidden));
      }
  }
  for (const model of [
    ...transition,
    ...manualDisabled,
    ...mandatory,
    ...limited,
    optional,
    lastSonnet,
  ]) {
    for (const effort of effortLevels) {
      const id = "thinking/effort/" + model + "/" + effort;
      const sample = body(
        { thinking: withSummary, output_config: { effort } },
        model,
      );
      if (transition.includes(model) && effort === "xhigh")
        // Sources checked 2026-12-18 · msg.think.effort
        // https://platform.claude.com/docs/en/build-with-claude/effort
        // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
        yield* failure(
          id,
          notes.effort,
          sample,
          "The xhigh level is not supported.",
        );
      else
        // Sources checked 2026-12-18 · msg.think.effort
        // https://platform.claude.com/docs/en/build-with-claude/effort
        // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
        yield* cases(id, notes.effort, withThinking(sample));
    }
  }
}

function* displays(): Plan {
  for (const effort of effortLevels) {
    const id = "thinking/between/" + effort;
    const sample = body(
      {
        thinking: between,
        output_config: { effort },
        tools: [tool],
        messages: toolHistory,
      },
      lastSonnet,
    );
    if (["xhigh", "max"].includes(effort)) {
      // Sources checked 2026-12-18 · msg.think.between
      // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
      yield* failure(
        id,
        notes.between,
        sample,
        "between_tools requires an effort no higher than high.",
      );
    } else {
      // Sources checked 2026-12-18 · msg.think.between
      // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
      yield* cases(
        id,
        notes.between,
        content(
          sample,
          [
            thoughtBlock(["Checking the return trip."], "cHJvZ3Jlc3M="),
            toolBlock("toolu_02follow", call.name, call.input, toolInput),
          ],
          toolGate,
          { stop: "tool_use" },
        ),
      );
      // Sources checked 2026-12-18 · msg.think.between
      // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
      yield* cases(
        id + "-initial",
        notes.between,
        plain(
          body({ thinking: between, output_config: { effort } }, lastSonnet),
        ),
      );
    }
  }
  for (const [key, value] of Object.entries({
    display: "omitted",
    budget_tokens: 2048,
    block_binding: {},
  })) {
    // Sources checked 2026-12-18 · msg.think.between
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    yield* failure(
      "thinking/between/invalid-" + key,
      notes.between,
      body({ thinking: { ...between, [key]: value } }, lastSonnet),
      "between_tools accepts no additional fields.",
    );
  }
  // Sources checked 2026-12-18 · msg.think.between
  // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
  yield* failure(
    "thinking/between/other-model",
    notes.between,
    body({ thinking: between }, lastOpus),
    "This model does not support between_tools.",
  );
  // Sources checked 2026-12-18 · msg.think.display
  // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* cases(
    "thinking/skipped",
    notes.display,
    plain(
      body({ thinking: adaptive }, opus),
      {
        usage: bill(14, 4, { output_tokens_details: { thinking_tokens: 0 } }),
        deltaUsage: {
          output_tokens: 4,
          output_tokens_details: { thinking_tokens: 0 },
        },
      },
      ["Hi", " there."],
    ),
  );
  yield* displaysThinkingExplicit();
  // Sources checked 2026-12-18 · msg.think.display
  // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* cases(
    "thinking/redacted",
    notes.display,
    content(
      body({ thinking: withSummary }, lastOpus),
      [wholeBlock(redacted), textBlock(words)],
      phrase,
    ),
  );
  // Sources checked 2026-12-18 · msg.think.display
  // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
  // https://platform.claude.com/docs/en/api/beta/messages/create
  yield* failure(
    "thinking/display-disabled",
    notes.display,
    body({ thinking: { ...disabled, display: "summarized" } }, opus),
    "Display requires thinking.",
  );
}

function* displaysThinkingExplicit(): Plan {
  for (const display of ["summarized", "omitted"] as const) {
    const input = body({ thinking: { type: "adaptive", display } }, lastOpus);
    // Sources checked 2026-12-18 · msg.think.display
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* cases(
      "thinking/explicit-" + display,
      notes.display,
      withThinking(input, display),
    );
    const estimate = withThinking(input, display);
    estimate.events = estimate.events.map((event) => {
      const delta = event.delta as Obj | undefined;
      return delta?.type === "thinking_delta"
        ? {
            ...event,
            delta: {
              ...delta,
              estimated_tokens: display === "omitted" ? 0 : null,
            },
          }
        : event;
    });
    if (display === "omitted") {
      estimate.events.splice(
        3,
        0,
        {
          type: "content_block_delta",
          index: 0,
          delta: {
            type: "thinking_delta",
            thinking: "",
            estimated_tokens: null,
          },
        },
        ...[1024, 1024].map((estimated_tokens) => ({
          type: "content_block_delta",
          index: 0,
          delta: { type: "thinking_delta", thinking: "", estimated_tokens },
        })),
      );
      estimate.result.usage = bill(127, 2158, {
        output_tokens_details: { thinking_tokens: 2140 },
      });
      estimate.events[estimate.events.length - 2].usage = {
        output_tokens: 2158,
        output_tokens_details: { thinking_tokens: 2140 },
      };
    }
    // Sources checked 2026-12-18 · msg.think.display
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* cases(
      "thinking/estimate-" + display,
      notes.display,
      estimate,
      beta("thinking-token-count-2026-05-13"),
      "Estimated counts are display hints. Use the independently specified final usage for billing.",
    );
  }
  const updates = beta("thinking-display-updates-2026-08-18");
  for (const model of [
    "claude-fable-5-2",
    "claude-mythos-5-2",
    "claude-fable-5-1",
    "claude-mythos-5-1",
    lastOpus,
    lastSonnet,
    "claude-fable-5",
  ]) {
    const sample = body(
      {
        tools: [tool],
        messages: signedHistory,
        thinking: { type: "adaptive", display: "updates" },
      },
      model,
    );
    // Sources checked 2026-12-18 · msg.think.display
    // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
    // https://platform.claude.com/docs/en/api/beta/messages/create
    yield* cases(
      "thinking/updates/" + model,
      notes.display,
      content(
        sample,
        [
          thoughtBlock([""], "b21pdHRlZA=="),
          thoughtBlock(["Checking the next port."], "dXBkYXRl"),
          toolBlock("toolu_02follow", call.name, call.input, toolInput),
        ],
        toolGate,
        {
          stop: "tool_use",
          usage: bill(266, 130, {
            output_tokens_details: { thinking_tokens: 112 },
          }),
          deltaUsage: {
            output_tokens: 130,
            output_tokens_details: { thinking_tokens: 112 },
          },
        },
      ),
      updates,
    );
  }
}

function* bindings(): Plan {
  const api = beta("thinking-binding-controls-2026-08-01");
  const fixture = (model: string, behavior?: string) =>
    body(
      {
        tools: [tool],
        messages: [
          user,
          assistantTurn([thought, redacted, call]),
          toolResult(),
        ],
        thinking: {
          type: "adaptive",
          ...(behavior
            ? { block_binding: { prefix_mismatch_behavior: behavior } }
            : {}),
        },
      },
      model,
    );
  // Sources checked 2026-12-18 · msg.think.binding
  // https://platform.claude.com/docs/en/build-with-claude/preserved-thinking
  yield* cases(
    "thinking/binding/intact",
    notes.binding,
    withThinking(fixture(lastOpus), "omitted", { input_transformations: [] }),
    api,
  );
  const edits = [0, 1].map((n) => ({
    path: "messages.1.content." + n,
    reason: "prefix_binding_mismatch",
  }));
  for (const behavior of ["error", "drop_block", undefined]) {
    const input = { ...fixture(lastOpus, behavior), system: "New prefix." };
    if (behavior === "error") {
      // Sources checked 2026-12-18 · msg.think.binding
      // https://platform.claude.com/docs/en/build-with-claude/preserved-thinking
      yield* failure(
        "thinking/binding/error",
        notes.binding,
        input,
        "Thinking is bound to a different conversation.",
        api,
      );
      continue;
    }
    const type = behavior ? "thinking_dropped" : "thinking_mismatch_allowed";
    // Sources checked 2026-12-18 · msg.think.binding
    // https://platform.claude.com/docs/en/build-with-claude/preserved-thinking
    yield* cases(
      "thinking/binding/" + type,
      notes.binding,
      withThinking(input, "omitted", {
        input_transformations: edits.map((row) => ({ ...row, type })),
      }),
      api,
      "Opaque synthetic signatures. The mock selects the documented outcome. This does not test cryptographic verification.",
    );
  }
  for (const reason of [
    "model_binding_mismatch",
    "organization_binding_mismatch",
    "end_user_binding_mismatch",
  ]) {
    const entry = {
      type: "thinking_dropped",
      path: "messages.1.content.0",
      reason,
    };
    // Sources checked 2026-12-18 · msg.think.binding
    // https://platform.claude.com/docs/en/build-with-claude/preserved-thinking
    yield* cases(
      "thinking/binding/" + reason,
      notes.binding,
      withThinking(fixture(lastOpus), "omitted", {
        input_transformations: [entry],
      }),
      api,
      "Transformation reported by the provider. The client cannot infer the signature domain.",
    );
  }
  for (const required of [
    "claude-fable-5-2",
    "claude-mythos-5-1",
    "claude-mythos-5-2",
  ]) {
    // Sources checked 2026-12-18 · msg.think.binding
    // https://platform.claude.com/docs/en/build-with-claude/preserved-thinking
    yield* failure(
      "thinking/binding/default-reject-" + required,
      notes.binding,
      { ...fixture(required), system: "Edited prefix." },
      "Thinking is bound to a different conversation.",
      api,
    );
  }
  const changed = assistantTurn([
    { ...thought, signature: rawSignature.slice(0, -6) + "AAAA==" },
    call,
  ]);
  // Sources checked 2026-12-18 · msg.think.invalid msg.think.binding
  // https://platform.claude.com/docs/en/build-with-claude/thinking-troubleshooting
  // https://platform.claude.com/docs/en/build-with-claude/preserved-thinking
  yield* failure(
    "thinking/signature-modified",
    notes.invalid + " " + notes.binding,
    body(
      {
        tools: [tool],
        messages: [user, changed, toolResult()],
        thinking: withSummary,
      },
      opus,
    ),
    "Invalid thinking signature.",
    api,
  );
}

function* exceptions(): Plan {
  const cap = notes.invalid;
  for (const [key, args] of Object.entries({
    forced: { thinking: enabled, tools: [tool], tool_choice: { type: "any" } },
    named: {
      thinking: enabled,
      tools: [tool],
      tool_choice: { type: "tool", name: tool.name },
    },
    prefill: {
      thinking: enabled,
      messages: [user, { role: "assistant", content: "It leaves at " }],
    },
    budget: { thinking: { type: "enabled", reasoning_budget: 1024 } },
    missing: { thinking: { type: "enabled" } },
  }))
    // Sources checked 2026-12-18 · msg.think.invalid
    // https://platform.claude.com/docs/en/build-with-claude/thinking-troubleshooting
    yield* failure(
      "thinking/invalid/" + key,
      cap,
      body(args, older[1]),
      "Invalid manual thinking request.",
      legacy,
    );
  // Sources checked 2026-12-18 · msg.think.invalid
  // https://platform.claude.com/docs/en/build-with-claude/thinking-troubleshooting
  yield* failure(
    "thinking/invalid/adaptive-limit",
    cap,
    body(
      {
        thinking: { type: "adaptive", budget_tokens: 1024 },
      },
      lastOpus,
    ),
    "Do not pass a manual budget to adaptive thinking.",
  );
  // Sources checked 2026-12-18 · msg.think.legacy
  // https://platform.claude.com/docs/en/build-with-claude/thinking#configuring-thinking
  yield* cases(
    "thinking/legacy-max-adjacent",
    notes.legacy,
    withThinking(
      body(
        { thinking: { ...enabled, budget_tokens: 4095 }, max_tokens: 4096 },
        older[1],
      ),
    ),
    legacy,
  );
  // Sources checked 2026-12-18 · msg.think.invalid
  // https://platform.claude.com/docs/en/build-with-claude/thinking-troubleshooting
  yield* failure(
    "thinking/invalid/effort",
    cap,
    body({ thinking: adaptive, output_config: { effort: "turbo" } }, opus),
    "Unrecognized effort.",
  );
  // Sources checked 2026-12-18 · msg.think.invalid
  // https://platform.claude.com/docs/en/build-with-claude/thinking-troubleshooting
  yield* failure(
    "thinking/invalid/wrong-adaptive-budget",
    cap,
    body(
      {
        thinking: { type: "adaptive", reasoning_budget: 1024 },
      },
      lastOpus,
    ),
    "Adaptive thinking has no fixed budget.",
  );
  for (const [kind, value] of Object.entries({
    any: { type: "any" },
    named: { type: "tool", name: tool.name },
  })) {
    // Sources checked 2026-12-18 · msg.think.invalid
    // https://platform.claude.com/docs/en/build-with-claude/thinking-troubleshooting
    yield* failure(
      "thinking/invalid/forced-" + kind,
      cap,
      body({ tools: [tool], tool_choice: value, thinking: adaptive }, lastOpus),
      "Forced tool use is incompatible with this model.",
      current,
    );
  }
  yield* exceptionsThinkingTask();
}

function* exceptionsThinkingTask(): Plan {
  const taskAPI = beta("task-budgets-2026-03-13");
  for (const remaining of [undefined, 13, null, 20000]) {
    const task_budget = {
      type: "tokens",
      total: 20000,
      ...(remaining !== undefined ? { remaining } : {}),
    };
    const input = body(
      {
        max_tokens: 16000,
        thinking: adaptive,
        output_config: { effort: "xhigh", task_budget },
        messages: [user, { role: "assistant", content: "First result." }, next],
      },
      lastOpus,
    );
    // Sources checked 2026-12-18 · msg.think.task
    // https://platform.claude.com/docs/en/build-with-claude/task-budgets
    yield* cases(
      "thinking/task/" + String(remaining),
      notes.task,
      withThinking(input, "omitted"),
      taskAPI,
      "The task budget is advisory. A result can use more tokens than the remaining advisory allowance.",
    );
  }
  // Sources checked 2026-12-18 · msg.think.task
  // https://platform.claude.com/docs/en/build-with-claude/task-budgets
  yield* failure(
    "thinking/task/below-minimum",
    notes.task,
    body(
      {
        output_config: { task_budget: { type: "tokens", total: 19999 } },
      },
      opus,
    ),
    "A task budget must have at least 20000 tokens.",
    taskAPI,
  );
}

export function* thinking(): Plan {
  yield* profiles();
  yield* displays();
  yield* bindings();
  yield* exceptions();
}
