import {
  type Request,
  type Target,
  type Reply,
  both,
  json,
  live,
  signal,
  stream,
  type Frame,
  type Gate,
} from "../contract";
import {
  dialogue,
  route,
  same,
  single,
  variants,
  type Plan,
} from "../examples";
import { b64, jpeg, wave } from "../fixtures/media";
import { hydrogen, question, six } from "./common";
import { google } from "./jobs";
import { jsonSchema } from "./reasoning";
import {
  phrase,
  user,
  output,
  cases,
  modelTag,
  query,
  reply,
  textGate,
  count,
  thinking,
  generated,
  tool,
  fr,
  id,
  id2,
  first,
  toolTag,
  model,
  interaction,
  fc,
  second,
  url,
  summary,
  created,
  updated,
  open,
  event,
  usage,
  finish,
  delta,
  normal,
  streamTag,
  sig,
  stepEvents,
} from "./interaction-common";
import {
  googleFile,
  video,
  processing,
  content,
  hosted,
  board,
} from "./interaction-media";

function* modelCases(): Plan {
  for (const version of ["v1", "v1beta"])
    for (const [kind, input] of Object.entries({
      plain: question,
      typed: phrase(question),
      parts: [phrase("Pier 4. "), phrase(question)],
      history: [
        user(phrase("Nearest dock?")),
        output(phrase("North pier.")),
        user(phrase(question)),
      ],
    }))
      // Sources checked 2026-12-18 · gem.interaction.model
      // https://aistudio.google.com/api-reference/interactions-api/create-interaction
      yield* cases(
        version + "-" + kind,
        modelTag,
        query(input, { store: false }),
        [reply],
        textGate,
        {
          path: "/" + version + "/interactions",
          explicit: kind === "plain",
        },
      );
  const q = query("Timetable information. ".repeat(1650) + question, {
    system_instruction: "Use local time.",
    store: true,
    background: false,
    labels: { safety_identifier: "customer4", market: "北岸" },
    service_tier: "priority",
    cache_control: { mode: "off" },
    generation_config: {
      seed: 0,
      stop_sequences: ["end", "船"],
      thinking_level: "high",
      thinking_summaries: "auto",
      max_output_tokens: 8192,
    },
    safety_settings: [
      "hate_speech",
      "dangerous_content",
      "harassment",
      "sexually_explicit",
      "jailbreak",
    ].map((type, i) => ({
      type,
      threshold: [
        "block_low_and_above",
        "block_medium_and_above",
        "block_only_high",
        "off",
        "block_only_high",
      ][i],
      method: i % 2 ? "severity" : "probability",
    })),
  });
  const extra = {
    usage: {
      ...count(7160, 8, 78),
      initial_input_tokens: 7160,
      total_cached_tokens: 4096,
      input_tokens_by_modality: [{ modality: "text", tokens: 7160 }],
      cached_tokens_by_modality: [{ modality: "text", tokens: 4096 }],
      output_tokens_by_modality: [{ modality: "text", tokens: 8 }],
    },
  };
  // Sources checked 2026-12-18 · gem.interaction.model
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction
  yield* cases(
    "controls",
    modelTag,
    q,
    [thinking(true), reply],
    live(signal("Compare", "reasoning"), signal("times", "reasoning")),
    { extra },
  );
  yield* modelCasesSignature();
}

function* modelCasesSignature(): Plan {
  // Sources checked 2026-12-18 · gem.interaction.model
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction
  yield* cases(
    "signature",
    modelTag,
    query(question, {
      generation_config: {
        thinking_level: "xhigh",
        thinking_summaries: "none",
      },
    }),
    [thinking(false), reply],
    textGate,
    { extra: { usage: count(38, 8, 270) } },
  );
  for (const thinking_level of ["minimal", "low", "medium", "high"]) {
    // Sources checked 2026-12-18 · gem.interaction.model
    // https://aistudio.google.com/api-reference/interactions-api/create-interaction
    yield* cases(
      "level-" + thinking_level,
      modelTag,
      query(question, { generation_config: { thinking_level } }, six),
    );
  }
  const structured = query(question, {
    response_format: {
      type: "text",
      mime_type: "application/json",
      schema: jsonSchema,
    },
  });
  const result = '{"pier":4,"time":"09:35","overnight":false}';
  // Sources checked 2026-12-18 · gem.interaction.model
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction
  yield* cases(
    "format",
    modelTag,
    structured,
    [
      generated(
        [phrase(result)],
        [
          phrase('{"pier":4,'),
          phrase('"time":"09:35",'),
          phrase('"overnight":false}'),
        ],
      ),
    ],
    live("pier", "overnight"),
  );
  // Sources checked 2026-12-18 · gem.interaction.model
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction
  yield* cases(
    "incomplete",
    modelTag,
    query(question, { generation_config: { max_output_tokens: 8 } }),
    [reply],
    textGate,
    { extra: { status: "incomplete" } },
  );
}

function* functions(): Plan {
  const only = { allowed_tools: { mode: "any", tools: [tool.name] } };
  const validated = {
    allowed_tools: { mode: "validated", tools: [tool.name] },
  };
  for (const [label, tool_choice] of Object.entries({
    auto: "auto",
    any: "any",
    checked: "validated",
    only,
    validated,
  })) {
    const split = label !== "auto";
    const q = query("Compare the north and south piers.", {
      tools: [tool],
      generation_config: { tool_choice, stream_function_call_arguments: split },
      store: true,
    });
    const next = query([fr(id, { time: "09:35" }), fr(id2, "Closed.", true)], {
      previous_interaction_id: first,
      tools: [tool],
    });
    // Sources checked 2026-12-18 · gem.interaction.tool
    // https://aistudio.google.com/api-reference/interactions-api/create-interaction
    yield* variants(
      "gemini/interaction/call-" + label,
      toolTag,
      both,
      model(q),
      (mode) => [
        interaction(
          mode,
          mode === "sse" ? q : { ...q, generation_config: { tool_choice } },
          [thinking(false), fc(id, "North", split), fc(id2, "South", split)],
          live(
            signal("North", "arguments", 1),
            split
              ? signal("index", "arguments", 1)
              : signal("South", "arguments", 2),
          ),
          { extra: { status: "requires_action", usage: count(115, 47, 63) } },
        ),
        interaction(mode, next, [reply], textGate, {
          extra: { id: second, previous_interaction_id: first },
        }),
      ],
    );
  }
  // Sources checked 2026-12-18 · gem.interaction.tool
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction
  yield* cases(
    "none",
    toolTag,
    query(question, {
      tools: [tool],
      generation_config: { tool_choice: "none" },
    }),
  );
  const data = { type: "image", mime_type: "image/jpeg", data: jpeg };
  const history = [
    user(phrase(question)),
    thinking(false).full,
    fc(id, "North", true).full,
  ];
  for (const [key, value] of Object.entries({
    plain: "09:35",
    object: { time: "09:35", cancelled: false },
    array: [phrase("Board"), data],
    nested: { content: [phrase("09:35")] },
    documents: [
      phrase("Timetable."),
      {
        type: "document",
        mime_type: "application/pdf",
        uri: googleFile("leaflet"),
        processing: {
          type: "static",
          page_options: { start_page: 2, end_page: 4 },
        },
      },
    ],
    recordings: [
      { type: "audio", mime_type: "audio/wav", data: wave() },
      { ...video, processing },
    ],
  }))
    // Sources checked 2026-12-18 · gem.interaction.tool
    // https://aistudio.google.com/api-reference/interactions-api/create-interaction
    yield* cases(
      "stateless-" + key,
      toolTag,
      query([...history, fr(id, value)], { store: false, tools: [tool] }),
    );
  const setup = {
    type: "system_input",
    content: [phrase("Use ferry data only.")],
    added_tools: [tool],
  };
  const removal = { type: "system_input", removed_tools: [tool] };
  // Sources checked 2026-12-18 · gem.interaction.tool
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction
  yield* cases(
    "dynamic-history",
    toolTag,
    query(
      [
        setup,
        ...history,
        fr(id, "09:35"),
        output(phrase("09:35")),
        removal,
        user(phrase("Repeat it.")),
      ],
      {
        store: false,
      },
    ),
  );
}

function* state(): Plan {
  const q = query(question, { store: true });
  const target = model(q);
  const get = google(url + "/" + first, undefined, "GET");
  const full = {
    ...summary(hydrogen),
    steps: [user(phrase(question)), reply.full],
  };
  // Sources checked 2026-12-18 · gem.interaction.state
  // https://aistudio.google.com/api-reference/interactions-api/get-interaction-by-id
  // https://aistudio.google.com/api-reference/interactions-api/cancel-interaction-by-id
  // https://aistudio.google.com/api-reference/interactions-api/delete-interaction
  yield dialogue(
    "gemini/interaction/retrieve",
    "gem.interaction.state",
    "json",
    target,
    [
      interaction("json", q),
      same(get, json(full)),
      same(google(url + "/" + first, undefined, "DELETE"), { status: 204 }),
      same(
        get,
        json(
          {
            error: {
              code: "not_found",
              message: "Interaction is unavailable.",
            },
          },
          404,
        ),
      ),
    ],
    "Create returns generated steps. A stored GET can include user input. This provider uses an empty 204 delete response.",
  );
  const pending = {
    id: first,
    object: "interaction",
    model: hydrogen,
    created,
    updated: created,
    status: "in_progress",
    steps: [],
  };
  // Sources checked 2026-12-18 · gem.interaction.state
  // https://aistudio.google.com/api-reference/interactions-api/get-interaction-by-id
  // https://aistudio.google.com/api-reference/interactions-api/cancel-interaction-by-id
  // https://aistudio.google.com/api-reference/interactions-api/delete-interaction
  yield dialogue(
    "gemini/interaction/cancel",
    "gem.interaction.state",
    "json",
    target,
    [
      same(
        google(url, {
          ...q,
          background: true,
          webhook_config: {
            uris: ["https://example.invalid/events"],
            user_metadata: { job: "ferry" },
          },
        }),
        json(pending),
      ),
      same(get, json(pending)),
      same(
        google(url + "/" + first + "/cancel"),
        json({ ...pending, status: "cancelled", updated }),
      ),
    ],
  );
  const token = b64("next-chapter");
  const long = query("Prepare a detailed itinerary.", {
    generation_config: { max_output_tokens: 131072 },
  });
  // Sources checked 2026-12-18 · gem.interaction.continue
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction
  yield* variants(
    "gemini/interaction/continue",
    "gem.interaction.continue",
    both,
    model(long),
    (mode) => [
      interaction(mode, long, [reply], textGate, {
        extra: {
          status: mode === "sse" ? "incomplete" : "requires_continuation",
          continuation_token: token,
          usage: count(1024, 8, 65528),
        },
      }),
      interaction(
        mode,
        { ...long, continuation_token: token },
        [
          generated(
            [phrase("South pier.")],
            [phrase("South"), phrase(" pier.")],
          ),
        ],
        live("South", "pier"),
        {
          extra: {
            id: second,
            usage: { ...count(66560, 8, 300), initial_input_tokens: 1024 },
          },
        },
      ),
    ],
  );
}

function* streams(): Plan {
  const q = query(question, { stream: true, store: true });
  const target = model(q);
  const submit = google(url, q);
  const progress = [
    ...open(hydrogen),
    event("step.start", { index: 0, step: { type: "model_output" } }),
  ];
  yield* streamsErrorOpen(target, submit, progress);
  const checkpoint = b64("model-position-1");
  const prior = [
    ...progress,
    delta(0, phrase("A visible preface.")),
    event("interaction.status_update", {
      interaction_id: first,
      status: "in_progress",
      usage: count(56, 6, 65530),
      continuation_token: checkpoint,
    }),
  ];
  const paused = [
    ...prior,
    delta(0, phrase(" Later.")),
    delta(0, phrase(" Pending.")),
  ];
  // Sources checked 2026-12-18 · gem.interaction.resume gem.interaction.stream
  // https://aistudio.google.com/api-reference/interactions-api/get-interaction-by-id
  // https://aistudio.google.com/docs/streaming
  yield dialogue(
    "gemini/interaction/post-checkpoint",
    "gem.interaction.resume " + streamTag,
    "sse",
    target,
    [
      same(
        google(url, { ...q, generation_config: { max_output_tokens: 113000 } }),
        stream("sse", paused, { disconnect: true }),
        { ...live("Later", "Pending"), prefix: paused.slice(0, -1) },
      ),
      interaction(
        "sse",
        {
          ...q,
          generation_config: { max_output_tokens: 113000 },
          continuation_token: checkpoint,
        },
        [reply],
        textGate,
        {
          extra: {
            id: second,
            usage: { ...count(65592, 8, 32), initial_input_tokens: 56 },
          },
        },
      ),
    ],
    "Only the preface precedes the committed token. Do not append either subsequent fragment to the resumed request.",
  );
  const t = thinking(true);
  const args = fc(id, "North", true);
  const withTools = query(question, {
    stream: true,
    tools: [tool],
    generation_config: {
      thinking_summaries: "auto",
      stream_function_call_arguments: true,
    },
  });
  // Sources checked 2026-12-18 · gem.interaction.stream
  // https://aistudio.google.com/docs/streaming
  yield dialogue("gemini/interaction/steps", streamTag, "sse", target, [
    interaction(
      "sse",
      withTools,
      [t, args],
      live(signal("Compare", "reasoning"), signal("North", "arguments")),
      {
        extra: { status: "requires_action", usage: count(82, 18, 36) },
      },
    ),
  ]);
}

function* streamsErrorOpen(
  target: Target,
  submit: Request,
  progress: Frame[],
): Plan {
  const stop = event("step.stop", {
    index: 0,
    usage,
    step_usage: count(3, 8, 0),
  });
  const completed = finish(summary(hydrogen));
  const plan = (
    name: string,
    tag: string,
    frames: Frame[],
    gate: Gate | { control: "no-output" } = textGate,
  ) =>
    dialogue("gemini/interaction/" + name, tag, "sse", target, [
      same(submit, stream("sse", frames, { fragment: true }), gate),
    ]);
  const error = event("error", {
    error: { code: "gateway_timeout", message: "Deadline exceeded." },
  });
  // Sources checked 2026-12-18 · gem.interaction.errors
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:InteractionSseEvent
  yield plan(
    "error-open",
    "gem.interaction.errors",
    [...open(hydrogen), error],
    { control: "no-output" },
  );
  // Sources checked 2026-12-18 · gem.interaction.errors
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:InteractionSseEvent
  yield plan("error-late", "gem.interaction.errors", [
    ...progress,
    delta(0, normal[0], { metadata: { total_usage: count(54, 3, 0) } }),
    delta(0, normal[1]),
    error,
  ]);
  // Sources checked 2026-12-18 · gem.interaction.errors
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction#Resource:InteractionSseEvent
  yield plan("unknown", "gem.interaction.errors", [
    ...progress,
    event("provider.future", { text: "North" }),
    delta(0, { type: "future_delta", text: "North" }),
    delta(0, phrase("")),
    delta(0, normal[0]),
    delta(0, normal[1]),
    stop,
    ...completed,
  ]);
  const cursor = "turn2+evt=7/";
  const partial = [
    ...progress,
    delta(0, phrase("First"), { event_id: "e6" }),
    delta(0, phrase(" segment."), { event_id: cursor }),
  ];
  const resumed = [
    delta(0, phrase("North"), { event_id: "e8" }),
    delta(0, phrase(" pier."), { event_id: "e9" }),
    stop,
    ...completed,
  ];
  const follow = google(
    url + "/" + first + "?stream=true&last_event_id=turn2%2Bevt%3D7%2F",
    undefined,
    "GET",
  );
  // Sources checked 2026-12-18 · gem.interaction.resume gem.interaction.stream
  // https://aistudio.google.com/api-reference/interactions-api/get-interaction-by-id
  // https://aistudio.google.com/docs/streaming
  yield dialogue(
    "gemini/interaction/resume",
    "gem.interaction.resume " + streamTag,
    "sse",
    target,
    [
      same(
        submit,
        stream("sse", partial, { disconnect: true }),
        live("First", "segment"),
      ),
      same(follow, stream("sse", resumed), textGate),
    ],
  );
}

export function* interactions(): Plan {
  yield* modelCases();
  yield* functions();
  yield* content();
  yield* hosted();
  yield* state();
  yield* streams();
  yield* controls();
}

function* controls(): Plan {
  const tag = "gem.interaction.arguments";
  const invalid = "gem.interaction.invalid";
  const target = route("gemini", hydrogen);
  const bad = (message: string) =>
    json({ error: { code: "invalid_argument", message } }, 400);
  const state = {
    generation_config: {
      stream_function_call_arguments: true,
      tool_choice: "validated",
    },
    tools: [tool],
  };
  const q = query(question, state);
  const signed = {
    ...fc(id, "North", true),
    initial: { ...fc(id, "North", true).initial, signature: sig },
  };
  // Sources checked 2026-12-18 · gem.interaction.arguments
  // https://aistudio.google.com/docs/function-calling
  yield dialogue("gemini/interaction/argument-fragments", tag, "sse", target, [
    interaction(
      "sse",
      q,
      [thinking(false), signed],
      live(signal("North", "arguments", 1), signal("index", "arguments", 1)),
      {
        path: url + "?alt=sse",
        extra: { status: "requires_action", usage: count(128, 26, 17) },
      },
    ),
  ]);
  for (const [name, body] of Object.entries({
    missing: q,
    false: { ...q, stream: false },
    store: query(question, { background: true, store: false }),
  }))
    // Sources checked 2026-12-18 · gem.interaction.invalid
    // https://aistudio.google.com/docs/function-calling
    // https://aistudio.google.com/api-reference/interactions-api/get-interaction-by-id
    yield single(
      "gemini/interaction/bad-" + name,
      invalid,
      target,
      same(google(url, body), bad("Invalid interaction configuration.")),
    );
  // Sources checked 2026-12-18 · gem.interaction.invalid
  // https://aistudio.google.com/docs/function-calling
  // https://aistudio.google.com/api-reference/interactions-api/get-interaction-by-id
  yield single(
    "gemini/interaction/bad-cursor",
    invalid,
    target,
    same(
      google(url + "/" + first + "?last_event_id=e9", undefined, "GET"),
      bad("last_event_id requires stream=true."),
    ),
  );
  for (const [name, extra] of Object.entries({
    none: {
      generation_config: { ...state.generation_config, tool_choice: "none" },
    },
    hosted: { tools: [tool, { type: "google_search" }] },
    mcp: {
      tools: [
        tool,
        {
          type: "mcp_server",
          name: "pier",
          url: "https://example.invalid/mcp",
        },
      ],
    },
    file: {
      tools: [
        {
          ...tool,
          parameters: {
            type: "object",
            properties: { board: { type: "file_reference" } },
          },
        },
      ],
    },
  }))
    // Sources checked 2026-12-18 · gem.interaction.arguments
    // https://aistudio.google.com/docs/function-calling
    yield dialogue(
      "gemini/interaction/argument-invalid-" + name,
      tag,
      "sse",
      target,
      [
        same(
          google(url, { ...q, ...extra, stream: true }),
          bad("Cannot stream these function arguments."),
          {
            control: "rejected",
          },
        ),
      ],
      name === "file"
        ? "[INFERENCE] The guide prohibits file_reference. It does not define the exact declaration encoding. Treat this malformed shape as a probe."
        : undefined,
    );
  yield* controlsStableCheckpoint(target, bad);
}

function* controlsStableCheckpoint(
  target: Target,
  bad: (message: string) => Reply,
): Plan {
  const chapter = b64("next-decode");
  const extended = query(question, {
    generation_config: { max_output_tokens: 200000 },
  });
  const overview = count(450, 13, 65523);
  const next = event("interaction.status_update", {
    interaction_id: first,
    status: "requires_continuation",
    continuation_token: chapter,
    usage: overview,
  });
  // Sources checked 2026-12-18 · gem.interaction.continue
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction
  yield dialogue(
    "gemini/interaction/stable-checkpoint",
    "gem.interaction.continue",
    "sse",
    target,
    [
      same(
        google("/v1/interactions", { ...extended, stream: true }),
        stream("sse", [
          ...open(hydrogen),
          ...stepEvents(reply, 0),
          next,
          ...finish(
            summary(hydrogen, {
              status: "requires_continuation",
              usage: overview,
            }),
          ),
        ]),
        textGate,
      ),
      interaction(
        "sse",
        { ...extended, continuation_token: chapter },
        [reply],
        textGate,
        {
          path: "/v1/interactions",
          extra: { id: second },
        },
      ),
    ],
  );
  yield* controlsClick01();
  const finder = {
    type: "tool_search",
    name: "find",
    description: "Find a schedule tool.",
    execution: "client",
    parameters: { type: "object", properties: { query: { type: "string" } } },
  };
  const hidden = { ...tool, defer_loading: true };
  // Sources checked 2026-12-18 · gem.interaction.tool
  // https://aistudio.google.com/api-reference/interactions-api/create-interaction
  yield* cases(
    "client-search",
    toolTag,
    query(question, { tools: [hidden, finder] }),
  );
  for (const missing of ["call", "result"]) {
    const call = {
      id: "search",
      type: "tool_search_call",
      arguments: { function_names: ["departure"] },
      ...(missing === "call" ? {} : { signature: sig }),
    };
    const result = {
      call_id: "search",
      type: "tool_search_result",
      result: [tool],
      ...(missing === "result" ? {} : { signature: sig }),
    };
    const body = query(
      [
        user(phrase(question)),
        call,
        result,
        output(phrase("North.")),
        user(phrase("Repeat.")),
      ],
      {
        store: false,
        tools: [hidden, { type: "tool_search", execution: "server" }],
      },
    );
    // Sources checked 2026-12-18 · gem.interaction.tool
    // https://aistudio.google.com/api-reference/interactions-api/create-interaction
    yield* variants(
      "gemini/interaction/missing-search-signature-" + missing,
      toolTag,
      both,
      target,
      (mode) =>
        same(
          google(url, { ...body, stream: mode === "sse" }),
          bad("Retain tool search step signatures."),
          mode === "json" ? undefined : { control: "rejected" },
        ),
    );
  }
}

function* controlsClick01(): Plan {
  for (const environment of ["desktop", "mobile", "browser"]) {
    const computer = {
      type: "computer_use",
      environment,
      excluded_predefined_functions: ["type"],
      enable_prompt_injection_detection: true,
      disabled_safety_policies: ["data_modification"],
    };
    const action = {
      type: "function_call",
      name: "click",
      id: "click01",
      arguments: {
        x: 105,
        y: 205,
        intent: "Open the schedule.",
      },
    };
    const result = {
      type: "function_result",
      name: action.name,
      call_id: action.id,
      result: [board],
    };
    // Sources checked 2026-12-18 · gem.interaction.tool
    // https://aistudio.google.com/api-reference/interactions-api/create-interaction
    yield* cases(
      "computer-" + environment,
      toolTag,
      query(
        [user(phrase(question), board), thinking(false).full, action, result],
        {
          tools: [computer],
          store: false,
        },
      ),
    );
  }
}
