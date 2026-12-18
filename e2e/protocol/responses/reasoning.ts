import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import {
  astra,
  outputMessage,
  reasoningItem,
  respond,
  responses,
  responsesAPI,
  type Item,
} from "../fixtures/responses";
import {
  answer,
  ask,
  developer,
  exampleParts,
  follow,
  format,
  incremental,
  input,
  invalid,
  jsonPieces,
  lookup,
  model62,
  proof,
  result,
  sample,
  sequence,
  simple,
  timeTool,
  user,
} from "./common";

export const cipher = "gAAAAABfc2NoZWR1bGVfY29tcGxldGVfY2lwaGVydGV4dA==";
export const encrypted = reasoningItem("rs_saved", [], {
  encrypted_content: cipher,
  status: "completed",
}).full;
export const stateless = {
  store: false,
  include: ["reasoning.encrypted_content"],
};
export const reasoningUsage = {
  input_tokens: 111,
  input_tokens_details: {
    cached_tokens: 0,
    cache_write_tokens: 0,
    cache_write_tokens_details: { ttl_30m_tokens: 0, ttl_12h_tokens: 0 },
  },
  output_tokens: 424,
  output_tokens_details: { reasoning_tokens: 395 },
  total_tokens: 535,
};

function* models(): Plan {
  const regular = ["low", "medium", "high", "xhigh", "max"];
  const classic = ["none", ...regular];
  const supported: Record<string, string[]> = {
    "gpt-5": ["minimal", "low", "medium", "high"],
    "gpt-5.4": classic.slice(0, -1),
    "gpt-5.5": classic.slice(0, -1),
    "gpt-5.6": classic,
    "gpt-5.6-sol": classic,
    "gpt-5.6-terra": classic,
    "gpt-5.6-luna": classic,
    "gpt-6-astra": regular,
    "gpt-6-sol": classic,
    "gpt-6-luna": classic,
    "gpt-6.1-sol": regular,
    "gpt-6.1-terra": classic,
    "gpt-6.2-sol": regular,
    [model62]: regular,
    [astra]: regular,
  };
  for (const [model, allowed] of Object.entries(supported)) {
    for (const effort of allowed) {
      const reasoning = { effort };
      // Sources checked 2026-12-18 · resp.effort resp.effort.models
      // https://developers.openai.com/api/docs/guides/reasoning
      // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
      yield* simple(
        "effort/" + model + "/" + effort,
        "resp.effort resp.effort.models",
        ask({ reasoning }, model),
        {
          common: { reasoning },
          model: model === "gpt-5.6" ? "gpt-5.6-sol" : model,
        },
        model === "gpt-5"
          ? "Historical effort contract. GPT-5 retired on 2026-12-11."
          : undefined,
      );
    }
  }
  for (const mode of ["standard", "pro"]) {
    for (const effort of ["medium", "high", "max", null, undefined]) {
      const reasoning = { mode, ...(effort === undefined ? {} : { effort }) };
      // Sources checked 2026-12-18 · resp.effort resp.effort.models
      // https://developers.openai.com/api/docs/guides/reasoning
      // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
      yield* simple(
        "mode/" + mode + "-" + (effort === undefined ? "unset" : effort),
        "resp.effort resp.effort.models",
        ask({ reasoning }, "gpt-5.6-sol"),
        {
          common: {
            reasoning: {
              mode,
              effort: effort ?? "medium",
              context: "all_turns",
            },
          },
        },
      );
    }
  }
  for (const [model, automatic, contexts] of [
    ["gpt-5.5", "current_turn", ["current_turn", "auto"]],
    ["gpt-5.6-sol", "all_turns", ["auto", "current_turn", "all_turns"]],
    ["gpt-6.1-sol", "all_turns", ["current_turn", "all_turns"]],
  ] as const) {
    for (const context of contexts) {
      const body = input(
        [user(), encrypted, answer("msg_one"), user(follow)],
        {
          ...stateless,
          reasoning: { context },
        },
        model,
      );
      // Sources checked 2026-12-18 · resp.effort.models
      // https://developers.openai.com/api/docs/guides/reasoning
      // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
      yield* simple(
        "reasoning/context-" + model + "-" + context,
        "resp.effort.models",
        body,
        {
          common: {
            reasoning: {
              context: context === "auto" ? automatic : context,
              effort: "medium",
            },
          },
        },
      );
    }
  }
  yield* modelsUltrafast();
}

function* modelsUltrafast(): Plan {
  for (const model of [model62, "gpt-6.2-sol", "gpt-6-astra", "gpt-6.1-sol"]) {
    // Sources checked 2026-12-18 · resp.effort.models
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
    yield* simple(
      "ultrafast/" + model,
      "resp.effort.models",
      ask({ service_tier: "ultrafast" }, model),
      {
        common: { service_tier: "ultrafast" },
      },
    );
  }
  for (const model of [
    astra,
    model62,
    "gpt-6.2-sol",
    "gpt-6-astra",
    "gpt-6.1-sol",
  ]) {
    for (const effort of ["none", "minimal"])
      // Sources checked 2026-12-18 · resp.effort.models
      // https://developers.openai.com/api/docs/guides/reasoning
      // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
      yield* invalid(
        "effort/reject-" + model + "-" + effort,
        "resp.effort.models",
        ask({ reasoning: { effort } }, model),
        "reasoning.effort",
        "Select a supported reasoning effort.",
      );
  }
  for (const model of ["gpt-5", "gpt-5.4"]) {
    // Sources checked 2026-12-18 · resp.effort.models
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
    yield* invalid(
      "effort/unsupported-max-" + model,
      "resp.effort.models",
      ask({ reasoning: { effort: "max" } }, model),
      "reasoning.effort",
      "Max effort is unavailable on this model.",
    );
  }
  // Sources checked 2026-12-18 · resp.effort.models
  // https://developers.openai.com/api/docs/guides/reasoning
  // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
  yield* invalid(
    "effort/63-pro",
    "resp.effort.models",
    ask({ reasoning: { mode: "pro" } }),
    "reasoning.mode",
    "GPT-6.3 Astra does not support pro.",
  );
  // Sources checked 2026-12-18 · resp.effort.models
  // https://developers.openai.com/api/docs/guides/reasoning
  // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
  yield* invalid(
    "effort/63-ultrafast",
    "resp.effort.models",
    ask({ service_tier: "ultrafast" }),
    "service_tier",
    "Select fast or the default tier.",
  );
  for (const model of [model62, "gpt-6.2-sol", astra]) {
    // Sources checked 2026-12-18 · resp.effort.models
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
    yield* invalid(
      "effort/unsupported-flex-" + model,
      "resp.effort.models",
      ask({ service_tier: "flex" }, model),
      "service_tier",
      "Flex is unavailable for this model.",
    );
    for (const [field, value] of Object.entries({
      temperature: 0,
      top_p: 0.9,
      top_logprobs: 1,
      include: ["message.output_text.logprobs"],
    })) {
      // Sources checked 2026-12-18 · resp.controls
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      yield* invalid(
        "sampling/" + model + "-" + field,
        "resp.controls",
        ask({ [field]: value }, model),
        field,
        "Omit this setting on the selected model.",
      );
    }
  }
}

function reasoned(raw = false): Item {
  const id = "rs_returned";
  const item = reasoningItem(
    id,
    [
      ["Compare", " the times"],
      ["Use", " local time."],
    ],
    {
      encrypted_content: cipher,
      status: "completed",
      ...(raw
        ? {
            content: [
              { type: "reasoning_text", text: "Synthetic reasoning only." },
            ],
          }
        : {}),
    },
  );
  item.added = {
    ...item.added,
    status: "in_progress",
    encrypted_content: "gAAAAABfc2",
    ...(raw ? { content: [] } : {}),
  };
  if (!raw) return item;
  const keys = { item_id: id, content_index: 0 };
  item.inner.push(
    { type: "response.reasoning_text.delta", ...keys, delta: "Synthetic " },
    {
      type: "response.reasoning_text.delta",
      ...keys,
      delta: "reasoning only.",
    },
    {
      type: "response.reasoning_text.done",
      ...keys,
      text: "Synthetic reasoning only.",
    },
  );
  return item;
}

function* reasoning(): Plan {
  const options = {
    reasoning: { summary: "auto", effort: "high" },
    ...stateless,
  };
  const wire = responses(
    ask(options),
    [
      reasoned(),
      outputMessage(exampleParts, "msg_done", { phase: "final_answer" }),
    ],
    live(signal("Compare", "reasoning"), signal("local time", "reasoning")),
    {
      usage: reasoningUsage,
      common: { reasoning: options.reasoning, input_transformations: [] },
    },
  );
  // Sources checked 2026-12-18 · resp.reasoning resp.include resp.usage
  // https://developers.openai.com/api/docs/guides/reasoning
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample(
    "reasoning/layers",
    "resp.reasoning resp.include resp.usage",
    wire,
  );
  const raw = responses(
    ask(options),
    [reasoned(true), outputMessage(exampleParts)],
    live(signal("Synthetic", "reasoning"), signal("only.", "reasoning")),
    { usage: reasoningUsage, common: { reasoning: options.reasoning } },
  );
  const note =
    "Schema compatibility probe. Public models normally expose only opt-in summaries.";
  // Sources checked 2026-12-18 · resp.reasoning
  // https://developers.openai.com/api/docs/guides/reasoning
  yield* sample(
    "reasoning/typed-content",
    "resp.reasoning",
    raw,
    responsesAPI,
    note,
  );
  // Sources checked 2026-12-18 · resp.stream.calls
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental("reasoning/raw-event", "resp.stream.calls", raw, note);
  for (const [tag, model, field, summary] of [
    ["preferred", "o4-mini", "summary", "detailed"],
    ["auto", astra, "summary", "auto"],
    ["legacy", "o4-mini", "generate_summary", "detailed"],
    ["legacy-auto", "gpt-5", "generate_summary", "auto"],
  ] as const) {
    const reasoning = { [field]: summary };
    // Sources checked 2026-12-18 · resp.reasoning resp.effort
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
    yield* sample(
      "summary/" + tag,
      "resp.reasoning resp.effort",
      responses(
        ask({ reasoning }, model),
        [
          reasoningItem("rs_compact", [["Check", " the time."]], {
            status: "completed",
          }),
          outputMessage(exampleParts),
        ],
        live(signal("Check", "reasoning"), signal("time", "reasoning")),
        { common: { reasoning: { summary } }, usage: reasoningUsage },
      ),
      responsesAPI,
      model === astra
        ? undefined
        : "Historical summary settings on a retired model. See OpenAI deprecations.",
    );
  }
  yield* reasoningSummaryConcise();
  const first = reasoned().full;
  const history = [
    user(),
    first,
    outputMessage(exampleParts, "msg_done", { phase: "final_answer" }).full,
    user(follow),
  ];
  // Sources checked 2026-12-18 · resp.reasoning
  // https://developers.openai.com/api/docs/guides/reasoning
  yield* simple(
    "reasoning/final-ciphertext-replay",
    "resp.reasoning",
    input(history, options),
    { complete: { input_transformations: [] } },
    "Only the complete encrypted value from the final item appears in history.",
  );
  yield* reasoningRemoved();
}

function* reasoningSummaryConcise(): Plan {
  // Sources checked 2026-12-18 · resp.effort
  // https://developers.openai.com/api/docs/guides/reasoning
  // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.3-astra
  yield* simple(
    "summary/concise",
    "resp.effort",
    ask(
      {
        reasoning: { summary: "concise" },
        tools: [
          {
            type: "computer_use_preview",
            display_width: 1024,
            display_height: 768,
            environment: "browser",
          },
        ],
        truncation: "auto",
      },
      "computer-use-preview",
    ),
    { common: { reasoning: { summary: "concise" } } },
  );
  for (const [tag, extra] of Object.entries({
    absent: {},
    nullable: { encrypted_content: null },
    present: { encrypted_content: cipher },
  })) {
    const item = reasoningItem("rs_" + tag, [], extra);
    // Sources checked 2026-12-18 · resp.reasoning
    // https://developers.openai.com/api/docs/guides/reasoning
    yield* sample(
      "reasoning/empty-" + tag,
      "resp.reasoning",
      responses(
        ask(tag === "present" ? stateless : {}),
        [item, outputMessage(exampleParts)],
        proof,
      ),
    );
  }
  const interrupted = reasoningItem(
    "rs_limited",
    [["Compare", " departures"]],
    {
      status: "incomplete",
      encrypted_content: null,
    },
  );
  interrupted.inner = interrupted.inner.map((e) =>
    e.type === "response.reasoning_summary_part.done"
      ? { ...e, status: "incomplete" }
      : e,
  );
  // Sources checked 2026-12-18 · resp.incomplete resp.reasoning
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/docs/guides/reasoning
  yield* sample(
    "reasoning/interrupted-summary",
    "resp.incomplete resp.reasoning",
    responses(
      ask({ reasoning: { summary: "auto" }, max_output_tokens: 32 }),
      [interrupted],
      live(signal("Compare", "reasoning"), signal("departures", "reasoning")),
      {
        status: "incomplete",
        incomplete: "max_output_tokens",
        usage: {
          input_tokens: 29,
          input_tokens_details: { cached_tokens: 0, cache_write_tokens: 0 },
          output_tokens: 32,
          output_tokens_details: { reasoning_tokens: 32 },
          total_tokens: 61,
        },
      },
    ),
  );
  const defaultCipher = reasoningItem("rs_by_default", [], {
    encrypted_content: cipher,
  });
  defaultCipher.added.encrypted_content = "gAAAAABfc2";
  // Sources checked 2026-12-18 · resp.reasoning
  // https://developers.openai.com/api/docs/guides/reasoning
  yield* sample(
    "reasoning/cipher-no-include",
    "resp.reasoning",
    responses(
      ask({ store: false }),
      [defaultCipher, outputMessage(exampleParts)],
      proof,
      {
        usage: reasoningUsage,
      },
    ),
  );
}

function* reasoningRemoved(): Plan {
  for (const [reason, change] of Object.entries({
    prefix_mismatch: {},
    model_mismatch: {},
    organization_mismatch: {},
    end_user_mismatch: { safety_identifier: "usr_next" },
    turn_boundary: { reasoning: { context: "current_turn" } },
  })) {
    const body = input(
      [
        developer(reason === "prefix_mismatch" ? "Revised prefix." : undefined),
        user(),
        encrypted,
        answer("msg_keep"),
        user(follow),
      ],
      { ...stateless, ...change },
      reason === "turn_boundary" ? "gpt-5.6-sol" : model62,
    );
    const removed = [
      { type: "reasoning", action: "removed", id: encrypted.id, reason },
    ];
    // Sources checked 2026-12-18 · resp.reasoning.removal
    // https://developers.openai.com/api/docs/guides/reasoning
    yield* simple(
      "reasoning/removed-" + reason,
      "resp.reasoning.removal",
      body,
      {
        common: { input_transformations: removed },
      },
    );
  }
  const downstream = {
    ...encrypted,
    id: "rs_after",
    encrypted_content: "gAAAAABfc2Vjb25kX3JlYXNvbg==",
  };
  for (const edit of [false, true]) {
    const history = [
      user(),
      encrypted,
      lookup("before"),
      result("before", edit ? "09:36" : "09:35"),
      downstream,
      answer("msg_same"),
      user(follow),
    ];
    const input_transformations = edit
      ? [
          {
            id: downstream.id,
            type: "reasoning",
            action: "removed",
            reason: "prefix_mismatch",
          },
        ]
      : [];
    // Sources checked 2026-12-18 · resp.reasoning.removal
    // https://developers.openai.com/api/docs/guides/reasoning
    yield* simple(
      "reasoning/edit-middle-" + edit,
      "resp.reasoning.removal",
      input(history, { ...stateless, tools: [timeTool] }),
      { common: { input_transformations } },
      "The first ciphertext precedes the changed tool output. The second follows it.",
    );
  }
  const changes = ["rs_north", "rs_east"].map((id) => ({
    type: "reasoning",
    action: "removed",
    reason: "prefix_mismatch",
    id,
  }));
  // Sources checked 2026-12-18 · resp.reasoning.removal
  // https://developers.openai.com/api/docs/guides/reasoning
  yield* sample(
    "reasoning/multiple-removals",
    "resp.reasoning.removal",
    responses(
      input(
        [
          developer("Edited"),
          user(),
          { ...encrypted, id: "rs_north" },
          lookup("north"),
          result("north"),
          { ...downstream, id: "rs_east" },
          answer("msg_east"),
          user(follow),
        ],
        { ...stateless, tools: [timeTool] },
      ),
      [
        reasoningItem("rs_fresh", [], { encrypted_content: "gAAAAABfbmV3" }),
        outputMessage(exampleParts),
      ],
      proof,
      { common: { input_transformations: changes } },
    ),
  );
}

export const requestSettings = {
  reasoning: { effort: "low" },
  text: { format: { type: "text" } },
};
export const update = (values: Obj) => ({
  type: "configuration_update",
  ...values,
});
export const high = update({ reasoning: { effort: "high" } });
export const useSchema = update({ text: { format } });
export const changes = [
  user(),
  answer("msg_a"),
  high,
  user(follow),
  answer("msg_b", "18:10."),
];

function* updates(): Plan {
  const replay = { ...requestSettings, ...stateless };
  const prompt = user("Give the place and hour.");
  const both = update({ reasoning: { effort: "max" }, text: { format } });
  for (const [tag, records] of Object.entries({
    previous: [...changes, useSchema, prompt],
    simultaneous: [user(), answer("msg_a"), both, prompt],
    preserve: [
      user(),
      answer("msg_a"),
      useSchema,
      user(follow),
      answer("msg_b", '{"place":"North","hour":18}'),
      high,
      prompt,
    ],
  })) {
    // Sources checked 2026-12-18 · resp.update
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://developers.openai.com/api/docs/guides/compaction
    yield* sample(
      "updates/" + tag,
      "resp.update",
      respond(input(records, replay), jsonPieces, { common: requestSettings }),
    );
  }
  // Sources checked 2026-12-18 · resp.update
  // https://developers.openai.com/api/docs/guides/reasoning
  // https://developers.openai.com/api/docs/guides/compaction
  yield* simple(
    "updates/reset",
    "resp.update",
    input(
      [
        user(),
        answer("msg_a"),
        both,
        user(follow),
        answer("msg_b", '{"place":"North","hour":18}'),
        update({ text: { format: { type: "text" } } }),
        prompt,
      ],
      replay,
    ),
    { common: requestSettings },
  );
  yield* updatesRespLow(prompt, both);
  for (const [tag, change, extra, key] of [
    [
      "object",
      { text: { format: { type: "json_object" } } },
      {},
      "input[2].text.format",
    ],
    ["empty", {}, {}, "input[2]"],
    [
      "truncation",
      { reasoning: { effort: "high" } },
      { truncation: "auto" },
      "truncation",
    ],
  ] as const) {
    // Sources checked 2026-12-18 · resp.update
    // https://developers.openai.com/api/docs/guides/reasoning
    // https://developers.openai.com/api/docs/guides/compaction
    yield* invalid(
      "updates/invalid-" + tag,
      "resp.update",
      input([user(), answer("msg_prev"), update(change), prompt], {
        ...replay,
        ...extra,
      }),
      key,
      "This configuration update is not supported.",
    );
  }
  // Sources checked 2026-12-18 · resp.update
  // https://developers.openai.com/api/docs/guides/reasoning
  // https://developers.openai.com/api/docs/guides/compaction
  yield* invalid(
    "updates/inherit-truncation",
    "resp.update",
    ask({
      previous_response_id: "resp_with_update",
      truncation: "auto",
    }),
    "truncation",
    "Response history contains configuration updates.",
  );
}

function* updatesRespLow(
  prompt: { role: string; content: unknown },
  both: { type: string },
): Plan {
  const start = respond(
    ask({ ...requestSettings, store: true }),
    exampleParts,
    {
      id: "resp_low",
      common: requestSettings,
    },
  );
  const next = respond(
    input([both, user(follow)], {
      ...requestSettings,
      previous_response_id: "resp_low",
      store: true,
    }),
    jsonPieces,
    {
      id: "resp_high",
      common: { ...requestSettings, previous_response_id: "resp_low" },
    },
    "msg_high",
  );
  const end = respond(
    input([prompt], {
      ...requestSettings,
      previous_response_id: "resp_high",
      store: true,
    }),
    ['{"place":"East",', '"hour":10}'],
    {
      id: "resp_later",
      common: { ...requestSettings, previous_response_id: "resp_high" },
    },
    "msg_later",
  );
  // Sources checked 2026-12-18 · resp.update
  // https://developers.openai.com/api/docs/guides/reasoning
  // https://developers.openai.com/api/docs/guides/compaction
  yield* sequence("updates/inherited", "resp.update", [start, next, end]);
}

export function* responseReasoning(): Plan {
  yield* models();
  yield* reasoning();
  yield* updates();
}
