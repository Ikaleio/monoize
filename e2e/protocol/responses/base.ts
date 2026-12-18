import { both, live, signal, type Headers, type Obj } from "../contract";
import {
  type Plan,
  nativeGeneration,
  responsesTarget,
  single,
  variants,
} from "../examples";
import { rejected } from "../fixtures/failure";
import { uri, still } from "../fixtures/media";
import {
  assistant,
  astra,
  basicResponses,
  outputMessage,
  outputText,
  refusal,
  respond,
  responseInput,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import {
  answer,
  ask,
  basic,
  developer,
  exampleParts,
  format,
  incremental,
  input,
  instruction,
  invalid,
  jsonPieces,
  lookup,
  model62,
  result,
  sample,
  simple,
  subject,
  text,
  timeTool,
  user,
} from "./common";

function* history(): Plan {
  // Sources checked 2026-12-18 · resp.input
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "string",
    "resp.input",
    responseInput("  " + subject + "\r\n\r\n雪☃️\t"),
  );
  // Sources checked 2026-12-18 · resp.input
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "roles",
    "resp.input",
    input(
      [
        { role: "system", content: "Keep times local." },
        {
          type: "message",
          role: "developer",
          status: "completed",
          content: [text("Use the sample chart.")],
        },
        user([text("Departure?"), text("North."), text("\n")]),
        { role: "assistant", content: "I will check.", phase: null },
        { role: "user", type: "message", content: subject },
      ],
      { store: false, instructions: null, metadata: null },
      basicResponses,
    ),
  );
  // Sources checked 2026-12-18 · resp.input
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "turn-with-ids",
    "resp.input",
    input(
      [
        {
          ...developer([text(instruction)]),
          type: "message",
          status: "completed",
        },
        {
          ...user([text("From the east.")]),
          type: "message",
          status: "completed",
        },
        {
          type: "message",
          role: "assistant",
          status: "incomplete",
          id: "msg_partial",
          content: [
            {
              type: "output_text",
              text: "East had",
              annotations: [],
              logprobs: [],
            },
          ],
        },
        user("Finish the answer."),
      ],
      { truncation: "disabled", store: true },
      basicResponses,
    ),
  );
  for (const model of ["gpt-5.4", "gpt-5.5", model62, "gpt-6.2-sol", astra]) {
    const history = [
      developer(),
      user("Show the outward trip."),
      outputMessage(["Checking the departure board."], "msg_earlier", {
        phase: "commentary",
      }).full,
      lookup("outward"),
      result("outward"),
      answer("msg_outward"),
      user("And the return?"),
    ];
    const body = input(
      history,
      {
        instructions: "For this turn only, use the return schedule.",
        store: false,
        tools: [timeTool],
      },
      model,
    );
    const wire = responses(
      body,
      [
        outputMessage(["I found ", "the return row."], "msg_progress", {
          phase: "commentary",
        }),
        outputMessage(["Return", " at 18:10."], "msg_complete", {
          phase: "final_answer",
        }),
      ],
      live(signal("found", "text", 0), signal("18:10", "text", 1)),
    );
    // Sources checked 2026-12-18 · resp.phase resp.input
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.2-astra
    yield* sample("phase/" + model, "resp.phase resp.input", wire);
  }
  yield* historyAssistantPhase();
}

function* historyAssistantPhase(): Plan {
  // Sources checked 2026-12-18 · resp.phase
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/docs/guides/latest-model/gpt-6.2-astra
  yield* simple(
    "easy-assistant-phase",
    "resp.phase",
    input(
      [
        developer(),
        user(),
        {
          role: "assistant",
          phase: "commentary",
          content: "Reading the schedule.",
        },
        {
          type: "message",
          role: "assistant",
          phase: "final_answer",
          content: "09:35",
        },
        user("Which pier?"),
      ],
      { instructions: "Give just the number." },
    ),
    { id: "resp_easy" },
  );
  // Sources checked 2026-12-18 · resp.references
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "item-references",
    "resp.references",
    input(
      [
        { type: "item_reference", id: "msg_stored_context" },
        { id: "msg_stored_previous", type: "item_reference" },
        user("Summarize only the first reply."),
      ],
      { store: true, previous_response_id: null },
    ),
  );
  const prompt = {
    id: "pmpt_released",
    version: "12",
    variables: {
      harbor: "north",
      time: text("09:35"),
      map: {
        type: "input_image",
        detail: "auto",
        image_url: uri("image/gif", still),
      },
      sheet: { type: "input_file", file_id: "file-schedule" },
    },
  };
  // Sources checked 2026-12-18 · resp.references
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "legacy-prompt",
    "resp.references",
    basic({ prompt }),
    { common: { prompt } },
    "Historical prompt-object round trip. The public endpoint retired this facility.",
  );
  // Sources checked 2026-12-18 · resp.references
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* invalid(
    "retired-prompt",
    "resp.references",
    ask({ prompt }),
    "prompt",
    "Prompt objects are no longer supported.",
  );
  // Sources checked 2026-12-18 · resp.input
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "compatibility-extension",
    "resp.input",
    basic({
      metadata: { source: "wire" },
      opaque: { inner: [0, false, null, "", ["09:35"]] },
    }),
    {
      complete: {
        output_text: exampleParts.join(""),
        extension_v2: { status: null, values: ["", 4] },
      },
    },
    "Compatibility probe for a provider that sends an SDK-style convenience property on the wire.",
  );
}

const rates: Headers = {
  "x-request-id": "req_023sampleProvider",
  "openai-processing-ms": "237",
  "openai-version": "2020-10-01",
  "openai-organization": "org-wire",
  "x-ratelimit-limit-requests": "60",
  "x-ratelimit-remaining-requests": "58",
  "x-ratelimit-reset-requests": "1s",
  "x-ratelimit-limit-tokens": "25000",
  "x-ratelimit-remaining-tokens": "13237",
  "x-ratelimit-reset-tokens": "28.4s",
  "x-ratelimit-limit-project-tokens": "12000",
  "x-ratelimit-remaining-project-tokens": "5236",
  "x-ratelimit-reset-project-tokens": "6m0s",
};

function* controls(): Plan {
  const metadata = Object.fromEntries(
    Array.from({ length: 16 }, (_, i) => [
      i === 0 ? "k".repeat(64) : "m" + i,
      i === 0 ? "v".repeat(512) : String(i),
    ]),
  );
  const configuration = {
    access_programs: { cyber: "standard" },
    safety_identifier: "hash_test_408",
    metadata,
    temperature: 0,
    top_p: 0.87,
    max_output_tokens: 16,
    max_tool_calls: 2,
    service_tier: "default",
    top_logprobs: 0,
    truncation: "auto",
    parallel_tool_calls: false,
  };
  // Sources checked 2026-12-18 · resp.controls resp.usage
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "boundaries/minimum",
    "resp.controls resp.usage",
    basic({ ...configuration, store: false }),
    {
      created: 1_798_000_120.125,
      completed: 1_798_000_121.875,
      common: configuration,
    },
  );
  // Sources checked 2026-12-18 · resp.controls
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "boundaries/maximum",
    "resp.controls",
    basic({
      temperature: 2,
      top_p: 1,
      truncation: "disabled",
      user: "legacy-pier-12",
      store: true,
      top_logprobs: 20,
    }),
    {
      common: {
        user: "legacy-pier-12",
        top_logprobs: 20,
        truncation: "disabled",
      },
    },
  );
  // Sources checked 2026-12-18 · resp.controls
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "null-controls",
    "resp.controls",
    basic({
      store: null,
      include: null,
      temperature: null,
      top_p: null,
      top_logprobs: null,
      max_output_tokens: null,
      truncation: null,
      max_tool_calls: null,
      user: null,
      safety_identifier: null,
      parallel_tool_calls: null,
      service_tier: null,
    }),
    {
      common: {
        max_output_tokens: null,
        max_tool_calls: null,
        top_logprobs: null,
        safety_identifier: null,
        metadata: null,
        top_p: null,
        temperature: null,
        parallel_tool_calls: true,
      },
    },
  );
  yield* controlsTopP(metadata);
}

function* controlsTopP(metadata: { [k: string]: string }): Plan {
  // Sources checked 2026-12-18 · resp.controls
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "zero-top-p",
    "resp.controls",
    basic({ top_p: 0, include: [] }),
  );
  for (const [label, values, key] of [
    ["extra-pair", { metadata: { ...metadata, extra: "1" } }, "metadata"],
    ["long-key", { metadata: { ["k".repeat(65)]: "ok" } }, "metadata"],
    ["long-value", { metadata: { id: "v".repeat(513) } }, "metadata"],
    ["too-short", { max_output_tokens: 15 }, "max_output_tokens"],
    ["negative-temperature", { temperature: -0.01 }, "temperature"],
    ["large-temperature", { temperature: 2.01 }, "temperature"],
    ["large-top-p", { top_p: 1.01 }, "top_p"],
    ["negative-top-p", { top_p: -0.001 }, "top_p"],
    ["large-top-k", { top_logprobs: 21 }, "top_logprobs"],
    ["negative-top-k", { top_logprobs: -1 }, "top_logprobs"],
  ] as const)
    // Sources checked 2026-12-18 · resp.controls
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* invalid(
      "invalid/" + label,
      "resp.controls",
      basic(values),
      key,
      "Value outside the allowed range.",
    );
  for (const cyber of ["daybreak_blue", "daybreak_red"]) {
    // Sources checked 2026-12-18 · resp.controls
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* rejected(
      "responses/access/" + cyber,
      "resp.controls",
      responsesAPI,
      ask({ access_programs: { cyber } }),
      {
        status: 403,
        type: "permission_error",
        param: "access_programs.cyber",
        message: "Access to this program is unavailable.",
      },
    );
  }
  for (const [tag, storage_routing] of Object.entries({
    absentKey: {},
    nullable: null,
    nullKey: { routing_key: null },
    single: { routing_key: "N" },
    maximum: { routing_key: "Z".repeat(128) },
  })) {
    // Sources checked 2026-12-18 · resp.storage.routing
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* simple(
      "routing/" + tag,
      "resp.storage.routing",
      ask({ storage_routing, prompt_cache_key: "prefix-different" }),
      { common: { prompt_cache_key: "prefix-different" } },
    );
  }
  for (const key of ["", "Z".repeat(129)]) {
    // Sources checked 2026-12-18 · resp.storage.routing
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* invalid(
      "routing/size-" + key.length,
      "resp.storage.routing",
      ask({ storage_routing: { routing_key: key } }),
      "storage_routing.routing_key",
      "Expected a routing key of 1 to 128 characters.",
    );
  }
  for (const service_tier of ["priority", "fast"]) {
    for (const actual of ["fast", "priority", "default"]) {
      const model = actual === "priority" ? "gpt-5.6-sol" : astra;
      // Sources checked 2026-12-18 · resp.fast.returned
      // https://developers.openai.com/api/docs/guides/fast-mode
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      // https://developers.openai.com/api/reference/resources/responses/methods/compact
      yield* simple(
        "tier/" + service_tier + "-to-" + actual,
        "resp.fast.returned",
        ask({ service_tier }, model),
        {
          common: { service_tier: actual },
        },
      );
    }
  }
  yield* controlsSafety();
}

function* controlsSafety(): Plan {
  // Sources checked 2026-12-18 · resp.controls
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* simple(
    "safety/128",
    "resp.controls",
    ask({ safety_identifier: "a".repeat(128) }),
    {
      common: { safety_identifier: "a".repeat(128) },
    },
  );
  // Sources checked 2026-12-18 · resp.controls
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* invalid(
    "safety/129",
    "resp.controls",
    ask({ safety_identifier: "a".repeat(129) }),
    "safety_identifier",
    "Safety identifiers have a maximum length of 128.",
  );
  const clientId = "r".repeat(512);
  const headers = { "x-client-request-id": clientId };
  // Sources checked 2026-12-18 · resp.headers
  // https://developers.openai.com/api/reference/overview
  yield* variants(
    "responses/header/request",
    "resp.headers",
    both,
    (mode) => responsesTarget(basicResponses, mode),
    (mode) =>
      nativeGeneration(
        mode,
        responsesAPI,
        respond(basic(), exampleParts, { headers, replyHeaders: rates }),
      ),
  );
  // Sources checked 2026-12-18 · resp.headers
  // https://developers.openai.com/api/reference/overview
  yield* rejected(
    "responses/header/oversize",
    "resp.headers",
    {
      ...responsesAPI,
      headers: { "x-client-request-id": clientId + "x" },
    },
    basic(),
    {
      message: "X-Client-Request-Id must be at most 512 ASCII characters.",
      headers: rates,
    },
    { modes: both },
  );
  for (const stream of [false, null]) {
    // Sources checked 2026-12-18 · resp.controls
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield single(
      "responses/stream-" + String(stream),
      "resp.controls",
      responsesTarget(basicResponses, "json"),
      nativeGeneration(
        "json",
        responsesAPI,
        respond(basic({ background: false, stream })),
      ),
    );
  }
  for (const [service_tier, actual] of [
    ["auto", "default"],
    ["default", "default"],
    ["priority", "priority"],
    ["fast", "priority"],
    ["flex", "flex"],
    ["scale", "scale"],
  ]) {
    const model =
      service_tier === "flex"
        ? "gpt-5.4"
        : service_tier === "scale"
          ? basicResponses
          : astra;
    // Sources checked 2026-12-18 · resp.controls resp.usage
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* simple(
      "service/" + service_tier,
      "resp.controls resp.usage",
      ask({ service_tier }, model),
      {
        common: { service_tier: actual },
      },
    );
  }
}

function* structures(): Plan {
  for (const [tag, output] of Object.entries({
    strict: format,
    loose: { ...format, strict: false },
    nullable: { ...format, strict: null },
    object: { type: "json_object" },
    text: { type: "text" },
  })) {
    const isObject = tag === "object";
    const text = { format: output };
    const body = responseInput(
      "Return the example place and hour as JSON.",
      { text },
      isObject ? basicResponses : astra,
    );
    // Sources checked 2026-12-18 · resp.structure
    // https://developers.openai.com/api/docs/guides/structured-outputs
    yield* sample(
      "structure/" + tag,
      "resp.structure",
      respond(body, jsonPieces, { common: { text } }),
    );
  }
  for (const verbosity of ["low", "medium", "high", null]) {
    const text = { verbosity, format: { type: "text" } };
    // Sources checked 2026-12-18 · resp.structure
    // https://developers.openai.com/api/docs/guides/structured-outputs
    yield* simple("verbosity/" + verbosity, "resp.structure", ask({ text }), {
      common: { text },
    });
  }
  // Sources checked 2026-12-18 · resp.structure
  // https://developers.openai.com/api/docs/guides/structured-outputs
  yield* invalid(
    "structure/missing-required",
    "resp.structure",
    ask({
      text: {
        format: {
          ...format,
          schema: { ...format.schema, required: ["place"] },
        },
      },
    }),
    "text.format.schema",
    "Strict objects require every property.",
  );
  const refusalParts = ["I cannot", " confirm that."];
  const denials = assistant("msg_declined", [refusal(refusalParts)]);
  const declined = responses(
    ask({ text: { format } }),
    [denials],
    live(signal("cannot", "refusal"), signal("confirm", "refusal")),
    { common: { text: { format } } },
  );
  // Sources checked 2026-12-18 · resp.structure
  // https://developers.openai.com/api/docs/guides/structured-outputs
  yield* sample("structure/refusal", "resp.structure", declined);
  yield* structuresAnnotations();
}

function* structuresAnnotations(): Plan {
  const note = [
    {
      type: "url_citation",
      start_index: 2,
      end_index: 8,
      url: "https://example.invalid/piers",
      title: "Pier index",
    },
  ];
  const more = [
    {
      type: "file_citation",
      file_id: "file-sched",
      index: 5,
      filename: "表.pdf",
    },
    { type: "file_path", file_id: "file-map", index: 10 },
    {
      type: "container_file_citation",
      container_id: "cntr_01",
      file_id: "cfile_01",
      filename: "board.tsv",
      start_index: 6,
      end_index: 10,
    },
  ];
  const token = (token: string, logprob: number, alternatives: Obj[] = []) => ({
    token,
    bytes: Array.from(Buffer.from(token)),
    logprob,
    top_logprobs: alternatives,
  });
  const alt = { token: "北", bytes: [229, 140, 151], logprob: -2.51 };
  const all = [
    assistant("msg_annotation", [
      outputText(["🚢 ", "Harbor"], note, [
        [token("🚢 ", -0.095, [alt])],
        [token("Harbor", -0.0003)],
      ]),
      outputText(["Chart ", "file"], more, [
        [token("Chart ", -0.2)],
        [token("file", 0)],
      ]),
    ]),
  ];
  const wire = responses(
    basic({ top_logprobs: 20, include: ["message.output_text.logprobs"] }),
    all,
    live("🚢", "Chart"),
    { common: { top_logprobs: 20 }, fragment: true },
  );
  // Sources checked 2026-12-18 · resp.annotations resp.include
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample("annotations", "resp.annotations resp.include", wire);
  // Sources checked 2026-12-18 · resp.stream.lifecycle resp.logprobs.events live.batching
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://html.spec.whatwg.org/multipage/server-sent-events.html
  // https://developers.openai.com/api/docs/guides/websocket-mode
  yield* incremental(
    "parts-and-obfuscation",
    "resp.stream.lifecycle resp.logprobs.events live.batching",
    {
      ...wire,
      streamOptions: { include_obfuscation: true },
      events: wire.events.map((e, index) =>
        e.type === "response.output_text.delta"
          ? { ...e, obfuscation: "xPx" + index }
          : e,
      ),
    },
  );
  const noPadding = respond(basic(), ["Visible", " now"], {
    streamOptions: { include_obfuscation: false },
  });
  // Sources checked 2026-12-18 · resp.stream.lifecycle
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental("clear-delta", "resp.stream.lifecycle", noPadding);
}

export function* base(): Plan {
  yield* history();
  yield* controls();
  yield* structures();
}
