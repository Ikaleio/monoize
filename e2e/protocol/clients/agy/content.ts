import { both, live, request, signal, type Obj } from "../../contract";
import { dialogue, same, variants, type Plan } from "../../examples";
import { googleError } from "../../fixtures/errors";
import { b64, inline, jpeg, pcm } from "../../fixtures/media";
import { assistant, follow, start, text, visitor } from "../../gemini/common";
import {
  board,
  document,
  layers,
  remote,
  res,
  sheet,
  video,
} from "../../gemini/media";
import {
  cloud,
  cloudTarget,
  content,
  declaration,
  envelope,
  fieldsOnly,
  fn,
  head,
  model,
  native,
  ordinary,
  path,
  ping,
  proof,
  sample,
  service,
  signed,
  usage,
} from "./common";

const target = cloudTarget(model);
const dynamic = "agy.dynamic";
const media = "agy.media";
const privateTag = "agy.private";
const old = {
  functionCall: { id: "old1", name: fn.name, args: { port: "East" } },
  ...signed,
};
const returned = {
  id: "old1",
  name: fn.name,
  response: { output: "East gate." },
};
const result = { functionResponse: returned };
const second = {
  name: "arrival",
  description: "Get a return time.",
  parametersJsonSchema: {
    type: "object",
    properties: {
      dest: { type: "string" },
      options: { type: "array", items: { type: "string" } },
    },
    required: ["dest"],
    additionalProperties: false,
  },
  responseJsonSchema: {
    type: "object",
    properties: { time: { type: "string" } },
  },
};
const customMetadata = {
  ClientTag: "A",
  row_id: 0,
  details: { requested: true, empty: null, repeated: ["A", "A"] },
};
const source = {
  referenceId: "port4",
  web: {
    uri: "https://example.invalid/info",
    title: "Port 4",
    domain: "example.invalid",
    text: "Departures at nine.",
  },
};
const retrievalResult = {
  title: "Sailing schedule",
  uri: "https://example.invalid/port",
  content: "Times 09:35 and 10:35.",
  displayContent: "First sailing 09:35.",
  query: "ferry",
  annotations: { line: "4", lang: "zh-Hant" },
};
const declarations = { functionDeclarations: [fn, second] };

function* catalog(): Plan {
  const removed = { functionRemoval: { name: fn.name } };
  const added = {
    functionDeclaration: {
      ...second,
      shortDescription: "Return times.",
      deferLoading: true,
      cacheControl: { ttl: "300s" },
    },
  };
  const history = [
    start,
    assistant(old),
    visitor(result, removed, added, text("Now find the return.")),
  ];
  const q = service({ contents: history });
  const fresh = {
    functionCall: {
      id: "new2",
      name: second.name,
      args: { dest: "North", options: ["accessible"] },
    },
    ...signed,
  };
  const draft = text("Checking returns.", { thought: true });
  // Sources checked 2026-12-18 · agy.dynamic
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield* sample(
    "dynamic/remove-add",
    dynamic,
    q,
    content(
      [draft, fresh],
      [[draft], [fresh]],
      live(signal("Checking", "reasoning"), signal("North", "arguments")),
    ),
    fieldsOnly,
  );
  // Sources checked 2026-12-18 · agy.dynamic
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield* sample(
    "dynamic/complete-history",
    dynamic,
    service({
      contents: [
        ...history,
        assistant(fresh),
        visitor(
          {
            functionResponse: {
              name: second.name,
              id: "new2",
              response: { time: "19:05" },
            },
          },
          text("Repeat it."),
        ),
      ],
    }),
  );
  for (const mode of ["AUTO", "EXPLICIT", "OFF"]) {
    const cacheControl = { mode, ...(mode === "OFF" ? {} : { ttl: "3600s" }) };
    const cached = {
      ...fn,
      cacheControl: { ttl: "300s" },
      enableResponseGrounding: true,
      response: { type: "OBJECT", properties: { output: { type: "STRING" } } },
    };
    // Sources checked 2026-12-18 · agy.dynamic
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "dynamic/cache-" + mode,
      dynamic,
      service({
        cacheControl,
        tools: [{ functionDeclarations: [cached] }],
        contents: [
          visitor(
            text("Port index. ".repeat(200), {
              cacheControl: { ttl: "600s" },
              customMetadata,
            }),
          ),
          assistant(old),
          visitor(result, text("Next trip?", { customMetadata })),
        ],
      }),
      ordinary(),
      fieldsOnly,
    );
  }
  for (const implicitCacheConfig of [
    { ephemeralRetention: {} },
    { durableRetention: {} },
  ]) {
    // Sources checked 2026-12-18 · agy.dynamic
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "dynamic/retention-" + Object.keys(implicitCacheConfig)[0],
      dynamic,
      service({ implicitCacheConfig }),
      ordinary(),
      fieldsOnly,
    );
  }
  yield* catalogDynamicRetrieval();
}

function* catalogDynamicRetrieval(): Plan {
  const rag = {
    functionResponse: {
      ...returned,
      parts: [
        { retrievalResult },
        {
          retrievalResult: {
            ...retrievalResult,
            query: "other",
            annotations: { line: "8" },
            content: "Return at 19:05.",
          },
        },
      ],
    },
  };
  const annotated = text("North", {
    sourceAnnotations: [source],
    customMetadata,
  });
  // Sources checked 2026-12-18 · agy.dynamic agy.private
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351, master/prediction_service.proto @87729084.
  // https://antigravity.google/docs/getting-started/
  yield* sample(
    "dynamic/retrieval",
    dynamic + " " + privateTag,
    service({ contents: [start, assistant(old), visitor(rag)] }),
    content(
      [annotated, text(" at 09:35.")],
      [[annotated], [text(" at 09:35.")]],
      proof,
    ),
    fieldsOnly,
  );
  const replay = [start, assistant({ ...signed }, text("East.")), follow];
  for (const prefixMismatchBehavior of ["DROP", "ERROR"]) {
    const generationConfig = {
      thinkingConfig: {
        thinkingLevel: "HIGH",
        includeThoughts: true,
        prefixMismatchBehavior,
      },
    };
    // Sources checked 2026-12-18 · agy.dynamic
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "dynamic/prefix-" + prefixMismatchBehavior,
      dynamic,
      service({ generationConfig, contents: replay }),
      ordinary(),
      fieldsOnly,
    );
    const changed = service({
      generationConfig,
      contents: [visitor(text("Changed prefix")), ...replay.slice(1)],
    });
    if (prefixMismatchBehavior === "DROP") {
      // Sources checked 2026-12-18 · agy.dynamic
      // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
      // https://antigravity.google/docs/getting-started/
      yield* sample(
        "dynamic/prefix-dropped",
        dynamic,
        changed,
        ordinary({ usage: { ...usage, cachedContentTokenCount: 0 } }),
        "The scenario origin drops the stale prefix after a mismatch. Preserve the requested handling mode.",
      );
    } else {
      // Sources checked 2026-12-18 · agy.dynamic
      // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
      // https://antigravity.google/docs/getting-started/
      yield* variants(
        "agy/dynamic/prefix-rejected",
        dynamic,
        both,
        target,
        (mode) => {
          const down = request(path(mode), changed);
          return same(
            down,
            googleError("Prefix mismatch.", "INVALID_ARGUMENT", 400, [
              {
                "@type": "type.googleapis.com/google.rpc.BadRequest",
                fieldViolations: [
                  {
                    field: "request.contents[1].parts[0].thoughtSignature",
                    description: "Prefix changed.",
                  },
                ],
              },
            ]),
            mode === "json" ? undefined : { control: "rejected" },
            { ...down, path: cloud + down.path },
          );
        },
      );
    }
  }
}

function* mediaRequests(): Plan {
  const blob = {
    ...board.inlineData,
    displayName: "pier.png",
    toolInputOnly: true,
  };
  const file = {
    ...video.fileData,
    displayName: "ferry.mp4",
    toolInputOnly: false,
  };
  const audio = {
    ...remote("audio/mpeg", "clip20"),
    audioMetadata: { startOffset: "1.200s", endOffset: "4.250s" },
  };
  const pictures = visitor(
    { inlineData: blob, ...res("HIGH"), customMetadata },
    { fileData: file, ...layers, mediaProcessing: "STATIC" },
    audio,
    { ...sheet, ...res("LOW") },
    document,
    text("Which departure?"),
  );
  // Sources checked 2026-12-18 · agy.media
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield* sample("media/inputs", media, service({ contents: [pictures] }));
  const functionParts = [
    { ...board, mediaResolution: { numTokens: 256 } },
    { ...video, ...layers, mediaProcessing: "STATIC" },
    { ...video, mediaProcessing: "AGENTIC" },
    { ...document, ...res("MEDIUM") },
    { ...sheet, ...res("HIGH") },
    audio,
    { retrievalResult },
  ];
  for (const scheduling of ["WHEN_IDLE", "SILENT", "INTERRUPT"]) {
    const response = {
      functionResponse: { ...returned, scheduling, parts: functionParts },
    };
    // Sources checked 2026-12-18 · agy.media agy.dynamic
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "media/function-" + scheduling,
      media + " " + dynamic,
      service({
        tools: [
          { functionDeclarations: [{ ...fn, behavior: "NON_BLOCKING" }] },
        ],
        contents: [
          start,
          assistant(old),
          visitor(response, text("Describe the first platform.")),
        ],
      }),
      ordinary(),
      fieldsOnly,
    );
  }
  yield* mediaRequestsBuiltin3();
}

function* mediaRequestsBuiltin3(): Plan {
  const tools = [{ googleSearch: {} }, declaration];
  const call = {
    thoughtSignature: b64("probe"),
    toolCall: {
      toolType: "GOOGLE_SEARCH_WEB",
      id: "builtin3",
      args: { queries: ["Harbor"] },
    },
  };
  const found = {
    thoughtSignature: b64("reply"),
    toolResponse: {
      toolType: "GOOGLE_SEARCH_WEB",
      id: "builtin3",
      response: { search_suggestions: "<span>Dock</span>" },
    },
  };
  const note = text("First check.", { thought: true });
  const parts = [note, call, found, old];
  const mixed = {
    tools,
    toolConfig: { includeServerSideToolInvocations: true },
  };
  // Sources checked 2026-12-18 · agy.media
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield* sample(
    "media/tool",
    media,
    service(mixed),
    content(
      parts,
      parts.map((part) => [part]),
      live(signal("First", "reasoning"), signal("East", "arguments")),
    ),
  );
  // Sources checked 2026-12-18 · agy.media
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield* sample(
    "media/replay",
    media,
    service({
      ...mixed,
      contents: [start, assistant(...parts), visitor(result)],
    }),
  );
  const pixels = [inline("image/jpeg", jpeg), board];
  // Sources checked 2026-12-18 · agy.media
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield* sample(
    "media/returned-images",
    media,
    service(
      {
        generationConfig: { responseModalities: ["IMAGE", "TEXT"] },
      },
      { model: "gemini-nano-banana-3" },
    ),
    content(
      pixels,
      [[pixels[0]], [pixels[1]]],
      live(signal(jpeg, "media"), signal(board.inlineData.data, "media")),
      { modelVersion: "gemini-nano-banana-3" },
    ),
    fieldsOnly,
  );
  const first = pcm();
  const last = pcm(24000, 2400, 500);
  const audioPart = (data: string, willContinue: boolean) => ({
    inlineData: { mimeType: "audio/pcm;rate=24000", data, willContinue },
  });
  const q = service(
    {
      generationConfig: { responseModalities: ["AUDIO"] },
      tools: [],
      contents: [start],
    },
    { model: "gemini-3.8-flash-tts" },
  );
  // Sources checked 2026-12-18 · agy.media
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield* sample(
    "media/continued-blob",
    media,
    q,
    content(
      [
        audioPart(
          Buffer.concat([
            Buffer.from(first, "base64"),
            Buffer.from(last, "base64"),
          ]).toString("base64"),
          false,
        ),
      ],
      [[audioPart(first, true)], [audioPart(last, false)]],
      live(signal(first, "audio"), signal(last, "audio")),
      { modelVersion: q.model },
    ),
    fieldsOnly,
  );
}

function* argumentsStream(): Plan {
  const { schema, first, next, values } = argumentsStreamSchemaSetup();
  const { part, completed } = argumentsStreamPartSetup();
  for (const mode of ["AUTO", "ANY", "VALIDATED", "COMPOSITIONAL"]) {
    const q = service({
      tools: [{ functionDeclarations: [schema, second] }],
      toolConfig: {
        toolTurnLimit: 8,
        includeServerSideToolInvocations: false,
        functionCallingConfig: {
          mode,
          streamFunctionCallArguments: true,
          ...(mode === "ANY" || mode === "VALIDATED"
            ? { allowedFunctionNames: [fn.name, second.name] }
            : {}),
        },
      },
    });
    const steps = [
      [part([first], true, signed)],
      [part([next, values[0]], true)],
      [part(values.slice(1), false)],
    ];
    const result = content(
      [completed],
      steps,
      live(signal("Nor", "arguments"), signal("th 港", "arguments")),
      {
        before: head,
        between: [ping],
      },
    );
    // Sources checked 2026-12-18 · agy.arguments
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
    // https://antigravity.google/docs/getting-started/
    yield dialogue(
      "agy/arguments/partial-" + mode,
      "agy.arguments",
      "sse",
      target,
      [native("sse", q, result)],
      fieldsOnly,
    );
  }
  const settings = {
    mode: "ANY",
    streamFunctionCallArguments: true,
    parallelFunctionCallConfig: [
      { names: [fn.name], isOptional: false },
      { names: [second.name], isOptional: true },
    ],
  };
  const q = service({
    tools: [declarations],
    toolConfig: { functionCallingConfig: settings, toolTurnLimit: 4 },
  });
  const other = {
    functionCall: {
      id: "call-other",
      name: second.name,
      partialArgs: [{ jsonPath: "$.dest", stringValue: "West" }],
      willContinue: false,
    },
  };
  const result = content(
    [],
    [[part([first], true, signed)], [other], [part([next], false)], [text("")]],
    live(signal("Nor", "arguments"), signal("th 港", "arguments")),
  );
  // Sources checked 2026-12-18 · agy.arguments
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield dialogue(
    "agy/arguments/interleave",
    "agy.arguments",
    "sse",
    target,
    [native("sse", q, result)],
    fieldsOnly,
  );
  yield* parallelArgumentPaths();
  const empty = envelope({
    isKeepAlivePing: true,
    candidates: [{ content: assistant(part([first], true)) }],
  });
  // Sources checked 2026-12-18 · agy.arguments
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield dialogue(
    "agy/arguments/no-empty",
    "agy.arguments",
    "sse",
    target,
    [
      native("sse", q, {
        ...result,
        frames: [empty, ...result.frames],
      }),
    ],
    "A nested keepalive that happens to repeat an argument must not satisfy the live gate.",
  );
}
function* parallelArgumentPaths(): Plan {
  const { schema, first } = argumentsStreamSchemaSetup();
  const { part, completed } = argumentsStreamPartSetup();
  const marker = (value: string) => ({
    ...signal(value, "arguments", 0),
    callId: "call-one",
    jsonPath: "$.port",
  });
  const samePath = {
    functionCall: {
      id: "call-two",
      name: fn.name,
      partialArgs: [{ jsonPath: "$.port", stringValue: "North 海" }],
      willContinue: false,
    },
  };
  const request = service({
    tools: [{ functionDeclarations: [schema] }],
    toolConfig: {
      functionCallingConfig: {
        mode: "AUTO",
        streamFunctionCallArguments: true,
      },
    },
  });
  const signedFirst = { thoughtSignature: b64("first-of-parallel") };
  const overlap = content(
    [],
    [
      [part([first], true, signedFirst)],
      [samePath],
      [
        part(
          [{ jsonPath: "$.port", stringValue: "th ", willContinue: true }],
          true,
        ),
      ],
      [part([{ jsonPath: "$.port", stringValue: "港" }], false)],
      [text("")],
    ],
    live(marker("North "), marker("港")),
  );
  // Sources checked 2026-12-18 · agy.argumentId
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield dialogue(
    "agy/arguments/same-path",
    "agy.argumentId",
    "sse",
    target,
    [native("sse", request, overlap)],
    fieldsOnly,
  );
  const history = service({
    tools: [{ functionDeclarations: [schema] }],
    sessionId: "opaque-session-preflight",
    contents: [
      start,
      assistant({
        ...completed,
        thoughtSignature: b64("signed-prior-arguments"),
      }),
      visitor({
        functionResponse: {
          name: fn.name,
          id: "call-one",
          response: { time: "09:35", empty: "", matches: 0 },
        },
      }),
      follow,
    ],
  });
  // Sources checked 2026-12-18 · agy.argumentReplay
  // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
  // https://antigravity.google/docs/getting-started/
  yield* sample(
    "arguments/replay",
    "agy.argumentReplay",
    history,
    ordinary(),
    fieldsOnly,
  );
  yield* argumentsStreamArgumentsVisibility();
}

function argumentsStreamSchemaSetup() {
  const schema = {
    ...fn,
    parameters: {
      type: "OBJECT",
      properties: {
        port: { type: "STRING" },
        cost: { type: "NUMBER" },
        first: { type: "BOOLEAN" },
        note: { type: "STRING", nullable: true },
        options: { type: "ARRAY", items: { type: "STRING" } },
      },
      required: ["port"],
    },
  };
  const first = { jsonPath: "$.port", stringValue: "Nor", willContinue: true };
  const next = {
    jsonPath: "$.port",
    stringValue: "th 港",
    willContinue: false,
  };
  const values = [
    { jsonPath: "$.cost", numberValue: 0 },
    { jsonPath: "$.first", boolValue: false },
    { jsonPath: "$.note", nullValue: null },
    { jsonPath: "$.options[0]", stringValue: "Accessible" },
  ];
  return { schema, first, next, values };
}

function argumentsStreamPartSetup() {
  const part = (
    partialArgs: Obj[],
    willContinue: boolean,
    extra: Obj = {},
  ) => ({
    functionCall: { id: "call-one", name: fn.name, partialArgs, willContinue },
    ...extra,
  });
  const completed = {
    functionCall: {
      id: "call-one",
      name: fn.name,
      args: {
        port: "North 港",
        cost: 0,
        first: false,
        note: null,
        options: ["Accessible"],
      },
    },
    ...signed,
  };
  return { part, completed };
}

function* argumentsStreamArgumentsVisibility(): Plan {
  for (const rawThought of [true, false, undefined]) {
    const payload = service({
      generationConfig: {
        thinkingConfig: { includeThoughts: true, includeRawThoughts: true },
      },
    });
    const untrusted = text("North with no schedule.", {
      thought: true,
      ...(rawThought === undefined ? {} : { rawThought }),
    });
    const output = content(
      [
        untrusted,
        text("North 09:35", { thoughtSignature: b64("raw-thought-turn") }),
      ],
      [
        [untrusted],
        [text("North")],
        [text(" 09:35", { thoughtSignature: b64("raw-thought-turn") })],
      ],
      live("North", "09:35"),
    );
    // Sources checked 2026-12-18 · agy.argumentReplay
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "arguments/visibility-" + String(rawThought),
      "agy.argumentReplay",
      payload,
      output,
      fieldsOnly,
    );
  }
}

function* extensions(): Plan {
  for (const thinkingLevel of [
    "MINIMAL",
    "LOW",
    "MEDIUM",
    "HIGH",
    "EXTRA_HIGH",
    "XHIGH",
    "MAX",
  ]) {
    const q = service({
      generationConfig: {
        thinkingConfig: { includeThoughts: true, thinkingLevel },
      },
    });
    const outline = text("Compare departure times.", { thought: true });
    // Sources checked 2026-12-18 · agy.private
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351, master/prediction_service.proto @87729084.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "private/level-" + thinkingLevel,
      privateTag,
      q,
      content(
        [outline, text("North pier.", signed)],
        [[outline], [text("North pier.", signed)]],
        live(signal("Compare", "reasoning"), "North"),
      ),
      "Descriptor enum preservation only. This does not certify a model's supported levels.",
    );
  }
  for (const [name, controls] of Object.entries({
    probabilities: {
      requestLogprobs: true,
      requestTopKLogprobs: 3,
      requestLogprobsConfig: { skipBos: true, skipEos: false },
      responseLogprobs: true,
      logprobs: 3,
      logitBias: { "930": -1.25, "407": 0 },
      echo: false,
    },
    text: {
      minP: 0.125,
      responseStyle: "RESPONSE_STYLE_PRECISE",
      responseRegexConstraint: "^North.*$",
    },
    defaults: {
      thinkingConfig: { enableThinking: false, includeThoughts: false },
      skipSummaryOnResponse: false,
    },
    cache: {
      modelConfig: { featureSelectionPreference: "PRIORITIZE_QUALITY" },
    },
    automatic: {
      routingConfig: { autoMode: { modelRoutingPreference: "BALANCED" } },
    },
    manual: { routingConfig: { manualMode: { modelName: "gemini-4-neon" } } },
    response: { responseFormat: [{ text: { mime_type: "TEXT_PLAIN" } }] },
  }))
    // Sources checked 2026-12-18 · agy.private
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351, master/prediction_service.proto @87729084.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "private/options-" + name,
      privateTag,
      service({ generationConfig: controls }),
      ordinary(),
      fieldsOnly,
    );
  yield* extensionsBrief();
}

function* extensionsBrief(): Plan {
  const base = { id: "brief-40", toolType: "TOOL_RETRIEVER" };
  const selection = {
    toolCall: { ...base, args: { function_names: [second.name] } },
    ...signed,
  };
  const provided = {
    toolResponse: { ...base, response: { names: [second.name] } },
    thoughtSignature: b64("retained"),
  };
  for (const execution of ["SERVER", "CLIENT"]) {
    const toolSearch = {
      name: "find",
      description: "Find a tool.",
      execution,
      parameters: fn.parameters,
    };
    // Sources checked 2026-12-18 · agy.private
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351, master/prediction_service.proto @87729084.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "private/lookup-" + execution,
      privateTag,
      service({
        tools: [
          { toolSearch },
          {
            functionDeclarations: [
              { ...second, deferLoading: true, interimResponse: "ENABLED" },
            ],
          },
        ],
        contents: [
          start,
          assistant(selection, provided, text("Found.", signed)),
          follow,
        ],
      }),
      ordinary(),
      fieldsOnly,
    );
  }
  const providers = {
    web: {
      googleSearch: {
        searchTypes: { webSearch: {} },
        excludeDomains: ["invalid.example"],
        blockingConfidence: "BLOCK_HIGH_AND_ABOVE",
      },
    },
    image: { imageSearch: {} },
    enterprise: {
      enterpriseWebSearch: { excludeDomains: ["invalid.example"] },
    },
    maps: { googleMaps: { enableWidget: true } },
    url: { urlContext: {} },
    dynamic: {
      googleSearchRetrieval: {
        disableAttribution: false,
        dynamicRetrievalConfig: { mode: "MODE_DYNAMIC", dynamicThreshold: 0.4 },
      },
    },
    python: { codeExecution: { languages: ["PYTHON"] } },
    bash: { bash: {} },
    desktop: {
      computerUse: {
        environment: "ENVIRONMENT_DESKTOP",
        enableStrictBadUrlCheck: true,
        enablePromptInjectionDetection: true,
        excludedPredefinedFunctions: ["click"],
      },
    },
    retrieval: {
      retrieval: {
        vertexAiSearch: {
          datastore:
            "projects/protocol-lab/locations/global/collections/default/dataStores/schedule",
        },
      },
    },
    parallel: {
      parallelAiSearch: {
        enableZeroDataRetention: true,
        customConfigs: { kind: "query" },
      },
    },
    exa: { exaAiSearch: { customConfigs: { max_results: 3 } } },
  };
  for (const [name, tool] of Object.entries(providers))
    // Sources checked 2026-12-18 · agy.private
    // Antigravity CLI 1.5.32 macOS arm64 · descriptor file bytes · master/content.proto @87223776, master/tool.proto @86485351, master/prediction_service.proto @87729084.
    // https://antigravity.google/docs/getting-started/
    yield* sample(
      "private/tool-" + name,
      privateTag,
      service({ tools: [tool] }),
      ordinary(),
      fieldsOnly,
    );
}

export function* privateContent(): Plan {
  yield* catalog();
  yield* mediaRequests();
  yield* argumentsStream();
  yield* extensions();
}
