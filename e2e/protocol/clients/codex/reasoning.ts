import { live, signal, type Obj } from "../../contract";
import { type Plan, dialogue, type Generation } from "../../examples";
import {
  type Item,
  functionItem,
  item,
  outputMessage,
  reasoningItem,
} from "../../fixtures/responses";
import { jsonPieces, schema, text, timed } from "../../responses/common";
import { clientSnapshot } from "./headers";
import { codexModes, codexTarget } from "../codex-target";
import {
  type ClientOptions,
  another,
  answer,
  backend,
  basic,
  dev,
  initial,
  internal,
  model,
  ordinary,
  preview,
  reading,
  reference,
  pair,
  profile,
  proof,
  requestBody,
  sessionHeaders,
  turnId,
  userPrompt,
} from "./common";

const start = "cx.effort.persistent";
const pin = "cx.effort.pinned";
const update = "cx.effort.update";
const controls = "cx.request.controls";
const clock = "cx.clock";
const clockTools = {
  type: "namespace",
  name: "clock",
  description: "Tools for reading and waiting on time.",
  tools: [
    {
      type: "function",
      name: "curr_time",
      strict: false,
      description: "Return the current time in UTC.",
      parameters: {
        type: "object",
        properties: {},
        additionalProperties: false,
      },
    },
    {
      type: "function",
      name: "sleep",
      strict: false,
      description: "Wait for a duration or new input.",
      parameters: {
        type: "object",
        properties: {
          duration_ms: {
            type: "number",
            description: "Duration between 1 and 43200000.",
          },
        },
        required: ["duration_ms"],
        additionalProperties: false,
      },
    },
  ],
};
const tools = [ordinary, clockTools];
const disabled = { effort: "disabled" };
const high = { effort: "high" };
const select = (effort: string) => ({
  type: "configuration_update",
  reasoning: { effort },
});
const fragment = (id: string, value: string, kind: string) => ({
  type: "message",
  id: "msg_" + id,
  role: "developer",
  content: [text(value)],
  [internal]: { turn_id: turnId, content_item_kinds: [kind] },
});
const active = fragment(
  "mode",
  "<persistent_mode>\nComplete the example before the supplied deadline.\n</persistent_mode>",
  "persistent_mode.instructions",
);
const budget = fragment(
  "budget",
  "<developer_instructions>Use the available time.</developer_instructions>\n\n" +
    "The task deadline is 2026-12-24 04:21:10 UTC.",
  "persistent_mode.turn_budget",
);
const reminder = fragment(
  "reminder",
  "<current_time_reminder>It is 2026-12-23 04:21:10 UTC.</current_time_reminder>",
  "current_time.reminder",
);
const deadlineOnly = fragment(
  "replace",
  "<developer_instructions>The task deadline is 2026-12-24 16:21:10 UTC. This replaces the previous task deadline.</developer_instructions>",
  "persistent_mode.turn_budget",
);
const off = fragment(
  "mode_off",
  "<persistent_mode>\nThe previously provided persistent-mode instructions no longer apply.\n</persistent_mode>",
  "persistent_mode.instructions",
);
const removed = fragment(
  "budget_off",
  "The previous reasoning budget and deadline no longer apply.",
  "persistent_mode.turn_budget",
);
const request = [dev, active, budget, userPrompt, reminder];
const checked = {
  type: "function_call",
  id: "fc_time",
  call_id: "call_current",
  namespace: "clock",
  name: "curr_time",
  arguments: "{}",
  status: "completed",
};
const time = {
  type: "function_call_output",
  id: "fco_timestamp",
  call_id: checked.call_id,
  output: [text("It is 2026-12-23 04:25:00 UTC.")],
};
const read = {
  type: "function_call",
  id: "fc_read",
  name: ordinary.name,
  call_id: "call_read",
  arguments: '{"port":"north"}',
  status: "completed",
};
const result = {
  type: "function_call_output",
  call_id: read.call_id,
  output: "Next departure at 09:35.",
};
const working = [...request, checked, time, read, result];

export const persistentTurn = { input: request, tools, reasoning: disabled };

function* persistent(): Plan {
  yield* persistentEnabled();
  const cfg = clientSnapshot({ ...reference, reasoning_effort: "persistent" });
  const introduction = outputMessage(
    ["I will", " read the clock."],
    "msg_timing",
    { phase: "commentary" },
  );
  const currentCall = functionItem(
    checked.id,
    checked.call_id,
    checked.name,
    ["{}"],
    { namespace: "clock" },
  );
  yield* persistentCheckTime(cfg, introduction, currentCall);
  const held = { ...cfg.metadata, "x-codex-turn-state": "sample_state" };
  const initialTurn = backend(
    requestBody("ws", { input: initial, tools, reasoning: high }),
    [
      outputMessage(["A lookup", " is pending."], "msg_work", {
        phase: "commentary",
      }),
      item(read),
    ],
    live("lookup", "pending"),
    {
      id: "resp_prior",
      complete: { end_turn: false },
      replyHeaders: { "x-codex-turn-state": "sample_state" },
    },
  );
  const nextConfig = { metadata: held, timestamp: 1_798_000_125_000 };
  const nextTurn = timed(
    backend(
      requestBody(
        "ws",
        {
          input: [result, select("disabled"), active, budget, reminder],
          previous_response_id: "resp_prior",
          tools,
          reasoning: high,
        },
        nextConfig,
      ),
      [answer],
      proof,
      { id: "resp_switched" },
    ),
    1,
  );
  // Sources checked 2026-12-18 · cx.effort.pinned cx.delta
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/session/reasoning_effort.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield dialogue(
    "codex/persistent/delta",
    pin + " cx.delta",
    "ws",
    codexTarget(model, "ws", "ws"),
    [pair("ws", initialTurn), pair("ws", nextTurn, nextConfig)],
  );
  const fromStart = backend(
    requestBody("ws", persistentTurn, cfg),
    [introduction, currentCall],
    live("will", "clock"),
    { id: "resp_clock", complete: { end_turn: false } },
  );
  const refreshed = timed(
    backend(
      requestBody(
        "ws",
        {
          input: [time, deadlineOnly],
          previous_response_id: "resp_clock",
          tools,
          reasoning: disabled,
        },
        { ...cfg, timestamp: 1_798_000_125_000 },
      ),
      [answer],
      proof,
      { id: "resp_new_cutoff" },
    ),
    1,
  );
  // Sources checked 2026-12-18 · cx.effort.persistent cx.clock cx.delta
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs#L124-L216
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/current_time.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/sleep.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield dialogue(
    "codex/persistent/renew",
    start + " " + clock + " cx.delta",
    "ws",
    codexTarget(model, "ws", "ws"),
    [pair("ws", fromStart, cfg), pair("ws", refreshed, cfg)],
  );
}

function* persistentCheckTime(
  cfg: ClientOptions,
  introduction: Item,
  currentCall: Item,
): Plan {
  // Sources checked 2026-12-18 · cx.effort.persistent cx.clock
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs#L124-L216
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/current_time.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/sleep.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield* profile(
    "persistent/check-time",
    start + " " + clock,
    (mode) =>
      backend(
        requestBody(mode, persistentTurn, cfg),
        [introduction, currentCall],
        live("will", "clock"),
        {
          complete: { end_turn: false },
        },
      ),
    cfg,
  );
  // Sources checked 2026-12-18 · cx.clock
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/current_time.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/sleep.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield* basic("persistent/time-result", clock, {
    input: [...request, introduction.full, checked, time],
    tools,
    reasoning: disabled,
  });
  const sleep = functionItem(
    "fc_pause",
    "call_pause",
    "sleep",
    ['{"duration_ms":4', "3200000}"],
    {
      namespace: "clock",
    },
  );
  // Sources checked 2026-12-18 · cx.clock
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/current_time.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/sleep.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield* profile(
    "persistent/sleep",
    clock,
    (mode) =>
      backend(
        requestBody(
          mode,
          {
            input: [...request, checked, time],
            tools,
            reasoning: disabled,
          },
          cfg,
        ),
        [reading, sleep],
        preview,
        { complete: { end_turn: false } },
      ),
    cfg,
  );
  for (const [tag, value] of Object.entries({
    done: "Wall time: 43200.0001 seconds\nSleep completed.",
    interrupted: "Wall time: 15.0231 seconds\nSleep interrupted by new input.",
    unavailable: "failed to read current time",
  }))
    // Sources checked 2026-12-18 · cx.clock
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/current_time.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/sleep.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
    yield* basic(
      "persistent/wake-" + tag,
      clock,
      {
        input: [
          ...request,
          checked,
          time,
          reading.full,
          sleep.full,
          {
            type: "function_call_output",
            call_id: "call_pause",
            output: value,
          },
          ...(tag === "done"
            ? [deadlineOnly]
            : tag === "interrupted"
              ? [another]
              : []),
        ],
        tools,
        reasoning: disabled,
      },
      {},
      "This is a recorded-style tool result. The test performs no sleep or clock call.",
    );
}

function* persistentEnabled(): Plan {
  // Sources checked 2026-12-18 · cx.effort.persistent
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs#L124-L216
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield* basic(
    "persistent/enabled",
    start,
    persistentTurn,
    clientSnapshot({ ...reference, reasoning_effort: "persistent" }),
    "The CLI selects persistent locally. Its wire effort is disabled. The public hosted clock is absent.",
  );
  // Sources checked 2026-12-18 · cx.effort.persistent cx.clock
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs#L124-L216
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/current_time.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/sleep.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield* basic(
    "persistent/refreshed",
    start + " " + clock,
    { input: [...working, deadlineOnly], tools, reasoning: disabled },
    clientSnapshot({ ...reference, reasoning_effort: "persistent" }),
  );
  yield* persistentRemoval();
  const compact = {
    type: "compaction",
    id: "cmp_effort",
    encrypted_content: "gAAAAABfcGluX3Jlc2V0",
  };
  // Sources checked 2026-12-18 · cx.effort.pinned
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/session/reasoning_effort.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield* basic(
    "persistent/window",
    pin,
    {
      input: [dev, compact, active, budget, another],
      tools,
      reasoning: disabled,
    },
    {},
    "A new compacted context can establish a different top-level effort.",
  );
}

function* persistentRemoval(): Plan {
  // Sources checked 2026-12-18 · cx.effort.persistent cx.effort.pinned
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs#L124-L216
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/session/reasoning_effort.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield* basic(
    "persistent/removal",
    start + " " + pin,
    {
      input: [...working, select("medium"), off, removed, another],
      tools,
      reasoning: disabled,
    },
    clientSnapshot({ ...reference, reasoning_effort: "medium" }),
  );
  // Sources checked 2026-12-18 · cx.effort.persistent cx.clock
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs#L124-L216
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/current_time.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/tools/handlers/sleep.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
  yield* basic("persistent/no-clock-reading", start + " " + clock, {
    input: [
      ...request,
      fragment(
        "missing",
        "<current_time_unavailable>failed to read current time</current_time_unavailable>",
        "current_time.unavailable",
      ),
    ],
    tools,
    reasoning: disabled,
  });
  const changes: Record<string, Obj[]> = {
    enable: [
      ...initial,
      answer.full,
      select("disabled"),
      active,
      budget,
      another,
      reminder,
    ],
    roundTrip: [
      ...initial,
      answer.full,
      select("disabled"),
      active,
      budget,
      another,
      reminder,
      read,
      result,
      select("high"),
      off,
      removed,
    ],
    refresh: [
      ...initial,
      answer.full,
      select("disabled"),
      active,
      budget,
      another,
      reminder,
      checked,
      time,
      deadlineOnly,
    ],
  };
  for (const [name, input] of Object.entries(changes)) {
    // Sources checked 2026-12-18 · cx.effort.persistent cx.effort.pinned
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/context/world_state/persistent_mode.rs#L124-L216
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/session/reasoning_effort.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L36-L37
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/turn_metadata.rs#L74-L99
    yield* basic(
      "persistent/pinned-" + name,
      start + " " + pin,
      {
        input: [dev, select("high"), ...input.slice(1)],
        tools,
        reasoning: high,
      },
      clientSnapshot({
        ...reference,
        reasoning_effort: name === "roundTrip" ? "high" : "persistent",
      }),
    );
  }
}

function* effort(): Plan {
  for (const [source, resolved] of [
    ["supported-override", "high"],
    ["max-available", "max"],
    ["last-regular", "xhigh"],
    ["override-unsupported", "xhigh"],
    ["empty-profile", "medium"],
  ]) {
    // Sources checked 2026-12-18 · cx.effort.update
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/configuration_update.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models/reasoning_effort.rs#L9-L35
    yield* basic(
      "effort/ultra-" + source,
      update,
      {
        reasoning: { effort: resolved },
        input: [dev, select(resolved), userPrompt],
      },
      clientSnapshot({ ...reference, reasoning_effort: "ultra" }),
      "A synthetic model profile resolves the Ultra selection in the CLI before transmission.",
    );
  }
  for (const summary of ["auto", "concise", "detailed"]) {
    // Sources checked 2026-12-18 · cx.effort.update
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/configuration_update.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L311-L320
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1413-L1419
    yield* profile("effort/summary-" + summary, update, (mode) => {
      const reasoning = { ...high, summary };
      const body = requestBody(mode, {
        reasoning,
        stream_options: { reasoning_summary_delivery: "sequential_cutoff" },
      });
      const plan = reasoningItem(
        "rs_sequential",
        [
          ["Compare", " the schedule."],
          ["Check", " the day."],
        ],
        { encrypted_content: "gAAAAABfc3VtbWFyeQ==" },
      );
      plan.inner = plan.inner.map((e) =>
        e.type === "response.reasoning_summary_part.done" &&
        e.summary_index === 1
          ? { ...e, status: "incomplete" }
          : e,
      );
      return backend(
        body,
        [plan, answer],
        live(signal("Compare", "reasoning"), signal("day", "reasoning")),
      );
    });
  }
  // Sources checked 2026-12-18 · cx.effort.update
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/configuration_update.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield* basic(
    "effort/no-summary",
    update,
    { reasoning: { effort: "medium" } },
    {},
    "The None selection omits summary and stream_options.",
  );
  yield* effortCustom();
}

function* effortCustom(): Plan {
  // Sources checked 2026-12-18 · cx.effort.update
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/configuration_update.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield* basic(
    "effort/custom",
    update,
    { reasoning: { effort: "future-effort" } },
    {},
    "Model-defined string effort without a new in-context update.",
  );
  // Sources checked 2026-12-18 · cx.effort.update
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/configuration_update.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  yield* basic(
    "effort/last-change",
    update,
    {
      input: [...initial, answer.full, select("xhigh"), another],
      reasoning: high,
    },
    {},
    "The CLI collapses adjacent settings before sending this request. The last change is the only one on the wire.",
  );
  // Sources checked 2026-12-18 · cx.effort.update cx.number
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/configuration_update.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L275-L309
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models.rs#L140-L147
  yield* basic(
    "effort/remembered-string",
    update + " cx.number",
    {
      input: [...initial, answer.full, select("4096"), another],
      reasoning: { effort: 4096 },
    },
    {},
    "A model-defined value in restored history remains a string. The request-level value is numeric.",
  );
  // Sources checked 2026-12-18 · cx.effort.update cx.number
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/configuration_update.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L275-L309
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models.rs#L140-L147
  yield* basic("effort/string-overflow", update + " cx.number", {
    reasoning: { effort: "18446744073709551616" },
  });
  for (const mode of codexModes)
    for (const value of ["9007199254740993", "18446744073709551615"]) {
      const body = requestBody(mode, { reasoning: { effort: "U64_VALUE" } });
      const examples = pair(
        mode,
        backend(body, [answer], proof, { common: { reasoning: null } }),
      );
      const raw = JSON.stringify(examples.client.body).replace(
        '"U64_VALUE"',
        value,
      );
      for (const leg of [examples.client, examples.upstream]) {
        delete leg.body;
        leg.numericJSON = true;
        leg.raw = raw;
      }
      // Sources checked 2026-12-18 · cx.effort.update cx.number
      // Codex CLI 0.178.0 · OAuth client and wire types.
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/configuration_update.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs#L275-L309
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/openai_models.rs#L140-L147
      yield dialogue(
        "codex/effort/u64-" + value + "/" + mode,
        update + " cx.number",
        mode,
        codexTarget(model, mode, mode),
        [examples],
      );
    }
}

function* requestOptions(): Plan {
  for (const [name, config] of Object.entries({
    absent: {},
    unknown: { request_country: null },
    reported: { request_country: "JP" },
    standard: { access_programs: { cyber: "standard" } },
    blue: { access_programs: { cyber: "daybreak_blue" } },
    red: { access_programs: { cyber: "daybreak_red" } },
    firstParty: {
      include: ["reasoning.encrypted_content", "output.encrypted_content"],
    },
    short: { prompt_cache_options: { ttl: "30m" } },
    long: { prompt_cache_options: { ttl: "12h" } },
    sequential: { parallel_tool_calls: false },
  }))
    // Sources checked 2026-12-18 · cx.request.controls
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
    yield* basic("options/" + name, controls, config);
  // Sources checked 2026-12-18 · cx.request.controls
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  yield* basic(
    "options/tier-default",
    controls,
    {},
    {},
    "The explicit default selection suppresses both the service_tier field and the tier routing suffix.",
  );
  for (const tier of ["flex", "fast", "priority", "ultrafast"]) {
    const slug =
      tier === "ultrafast"
        ? "gpt-6.2-astra"
        : tier === "flex"
          ? "gpt-6.1-sol"
          : model;
    // Sources checked 2026-12-18 · cx.request.controls
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
    yield* basic(
      "options/tier-" + tier,
      controls,
      { model: slug, service_tier: tier },
      {
        headers: {
          ...sessionHeaders,
          "x-codex-routing-hint": "model=" + slug + ";tier=" + tier,
        },
      },
      tier === "fast"
        ? "Compatibility probe for a custom tier ID. The built-in Fast setting sends priority."
        : undefined,
    );
  }
  for (const verbosity of ["low", "medium", "high"])
    for (const strict of [false, true]) {
      const text = {
        verbosity,
        format: {
          type: "json_schema",
          name: "codex_output_schema",
          strict,
          schema,
        },
      };
      // Sources checked 2026-12-18 · cx.request.controls
      // Codex CLI 0.178.0 · OAuth client and wire types.
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
      yield* profile(
        "options/schema-" + verbosity + "-" + strict,
        controls,
        (mode) =>
          backend(
            requestBody(mode, { text }),
            [outputMessage(jsonPieces, "msg_structured")],
            live("North", "hour"),
          ),
      );
    }
  // Sources checked 2026-12-18 · cx.request.controls
  // Codex CLI 0.178.0 · OAuth client and wire types.
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
  yield* profile("options/no-text", controls, (mode) => {
    const body = requestBody(mode);
    delete body.text;
    return backend(body);
  });
}

export function* codexReasoning(): Plan {
  yield* persistent();
  yield* effort();
  yield* requestOptions();
  yield* transitions();
}

function* transitions(): Plan {
  for (const fixed of ["high", "disabled"]) {
    const other = fixed === "high" ? "disabled" : "high";
    const selected = [fixed, other, other, fixed];
    const updates = [[select(fixed)], [select(other)], [], [select(fixed)]];
    const snapshots = selected.map((choice, i) =>
      clientSnapshot(
        {
          ...reference,
          reasoning_effort: choice === "disabled" ? "persistent" : choice,
          turn_id: "019b1038-5310-7c01-a043-8b80a2a741b" + i,
          turn_started_at_unix_ms: 1_798_000_119_000 + 5000 * i,
        },
        {},
        { turn_id: "019b1038-5310-7c01-a043-8b80a2a741b" + i },
      ),
    );
    const prefixes: Obj[] = [dev];
    const sequence = [];
    for (const [index, choice] of selected.entries()) {
      const suffix = [
        ...updates[index],
        {
          ...userPrompt,
          id: "msg_select_" + index,
          content: [text("Continue " + index)],
        },
      ];
      const config = snapshots[index];
      const edits = { tools, reasoning: { effort: fixed } };
      const item = outputMessage(
        ["Turn " + index, " ready."],
        "msg_pinned_" + index,
        { phase: "final_answer" },
      );
      const plan = (body: Obj): Generation =>
        timed(
          backend(body, [item], live("Turn " + index, "ready"), {
            id: "resp_no_" + index,
          }),
          index,
        );
      // Sources checked 2026-12-18 · cx.effort.pinned cx.effort.update
      // Codex CLI 0.178.0 · OAuth client and wire types.
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/session/reasoning_effort.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/protocol/src/models/configuration_update.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
      yield dialogue(
        "codex/effort/full-" + fixed + "-" + index,
        pin + " " + update,
        "sse",
        codexTarget(model, "sse", "sse"),
        [
          pair(
            "sse",
            plan(
              requestBody(
                "sse",
                {
                  ...edits,
                  input: [...prefixes, ...suffix],
                },
                config,
              ),
            ),
            config,
          ),
        ],
        "The current local setting resolves to " +
          choice +
          ". Only changes append an update. This case contains the entire history.",
      );
      const socket = {
        ...config,
        headers: snapshots[0].headers,
        timestamp: 1_798_000_120_000 + 5000 * index,
      };
      const body = requestBody(
        "ws",
        {
          ...edits,
          input: index ? suffix : [dev, ...suffix],
          ...(index ? { previous_response_id: "resp_no_" + (index - 1) } : {}),
        },
        socket,
      );
      sequence.push(pair("ws", plan(body), socket));
      prefixes.push(...suffix, item.full);
    }
    // Sources checked 2026-12-18 · cx.effort.pinned cx.delta cx.metadata.ws
    // Codex CLI 0.178.0 · OAuth client and wire types.
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/session/reasoning_effort.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs#L1926-L1992
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/common.rs
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/core/src/client.rs
    yield dialogue(
      "codex/effort/transitions-" + fixed,
      pin + " cx.delta cx.metadata.ws",
      "ws",
      codexTarget(model, "ws", "ws"),
      sequence,
    );
  }
}
