import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import { geminiAPI, generate } from "../fixtures/gemini";
import { b64, inline, jpeg, webp } from "../fixtures/media";
import {
  assistant,
  body,
  config,
  count,
  custom,
  flash,
  follow,
  functions,
  hydrogen,
  invalid,
  sample,
  signed,
  simple,
  start,
  text,
  tool,
  visitor,
} from "./common";
import {
  board,
  document,
  layers,
  navigation,
  remote,
  res,
  sheet,
  video,
} from "./media";
import { jsonSchema, schema } from "./reasoning";

const fn = "gem.function";
const choice = "gem.selection";
const signature = "gem.signature.tools";
const media = "gem.tool.media";
export const call = (id: string, port: string, extra: Obj = {}) => ({
  functionCall: { id, name: tool.name, args: { port } },
  ...extra,
});
export const result = (
  id: string,
  output: Obj = { time: "09:35" },
  parts?: Obj[],
) => ({
  functionResponse: {
    id,
    name: tool.name,
    response: output,
    ...(parts ? { parts } : {}),
  },
});
const first = call("call-09", "North", signed);
const second = call("call-04", "South");
const third = call("call-11", "East", {
  thoughtSignature: b64("signed-step-2"),
});
const north = result("call-09");
const south = result("call-04", {
  error: { code: "CLOSED", retry: false, detail: null },
});
const east = result("call-11", { time: "10:31" });
const bothCalls = assistant(first, second);
const bothReplies = visitor(north, south);
const compare = visitor(text("Compare the north and south piers."));
const signedHistory = [compare, bothCalls, bothReplies];
const noInput = { name: "now", description: "Return the local clock time." };
const tools = [{ functionDeclarations: [tool, noInput] }];
const names = [noInput.name, tool.name];
const argumentsProof = live(
  signal("North", "arguments"),
  signal("South", "arguments"),
);
const settings = (mode: string, allowedFunctionNames?: string[]) => ({
  functionCallingConfig: {
    mode,
    ...(allowedFunctionNames ? { allowedFunctionNames } : {}),
  },
});

function* functionsAndChoices(): Plan {
  yield* functionsAndChoicesFunctionsSelect();
  const jsonFn = buildFunctionsAndChoicesJsonFn();
  const conditional = {
    ...jsonFn,
    parametersJsonSchema: {
      ...jsonFn.parametersJsonSchema,
      oneOf: [{ required: ["connection_ids"] }, { required: ["accessible"] }],
    },
  };
  // Sources checked 2026-12-18 · gem.function
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  yield* simple(
    "functions/conditional",
    fn,
    body({ tools: [{ functionDeclarations: [conditional] }] }),
    {},
    "The model can ignore sibling conditions. Keep them in the declaration.",
  );
  const openapi = { ...tool, response: schema };
  const multi = [{ functionDeclarations: [jsonFn, openapi, noInput] }];
  const lookup = {
    functionCall: {
      id: "call_4",
      name: jsonFn.name,
      args: {
        Location: { pier: "South" },
        connection_ids: [0, 23],
        accessible: false,
      },
    },
  };
  // Sources checked 2026-12-18 · gem.function
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  yield* custom(
    "functions/schemas",
    fn,
    body({ tools: multi }),
    [first, lookup],
    [[first], [lookup]],
    argumentsProof,
  );
  // Sources checked 2026-12-18 · gem.function
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  yield* simple(
    "functions/schema-results",
    fn,
    body({
      tools: multi,
      contents: [
        compare,
        assistant(first, lookup),
        visitor(
          result("call-09", {
            pier: 4,
            time: "09:35",
            overnight: false,
            fare: [2.5, null],
          }),
          {
            functionResponse: {
              name: jsonFn.name,
              id: "call_4",
              response: { pier: 3, time: "10:11", overnight: false },
            },
          },
        ),
      ],
    }),
  );
  yield* functionsAndChoicesClock();
  for (const [key, bad] of Object.entries({
    arguments: { ...jsonFn, parameters: tool.parameters },
    result: { ...jsonFn, response: schema },
    union: {
      ...jsonFn,
      parametersJsonSchema: {
        anyOf: [jsonSchema, jsonFn.parametersJsonSchema],
      },
    },
    array: { ...jsonFn, parametersJsonSchema: { type: "array" } },
    long: { ...tool, name: "a".repeat(129) },
    badName: { ...tool, name: "name with space" },
  }))
    // Sources checked 2026-12-18 · gem.function
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    yield* invalid(
      "functions/schema-invalid-" + key,
      fn,
      body({ tools: [{ functionDeclarations: [bad] }] }),
      "Invalid function declaration.",
    );
  yield* functionsAndChoicesStructuredSelection();
}

function buildFunctionsAndChoicesJsonFn() {
  const jsonFn = {
    name: "lookup",
    description: "Read a sailing and optional connections.",
    parametersJsonSchema: {
      type: "object",
      properties: {
        Location: {
          anyOf: [
            {
              type: "object",
              properties: { pier: { type: "string" } },
              required: ["pier"],
            },
            {
              type: "object",
              properties: { route: { type: "integer" } },
              required: ["route"],
            },
          ],
        },
        connection_ids: { type: "array", items: { type: "integer" } },
        accessible: { type: "boolean" },
      },
      required: ["Location"],
      additionalProperties: false,
    },
    responseJsonSchema: jsonSchema,
  };
  return jsonFn;
}

function* functionsAndChoicesFunctionsSelect(): Plan {
  for (const [label, toolConfig] of Object.entries({
    absent: undefined,
    defaults: {},
    automatic: settings("AUTO"),
    any: settings("ANY"),
    restricted: settings("ANY", [tool.name]),
    several: settings("ANY", names),
    checked: settings("VALIDATED"),
    allowChecked: settings("VALIDATED", names),
  })) {
    const q = body({
      tools,
      ...(toolConfig ? { toolConfig } : {}),
      contents: [compare],
    });
    // Sources checked 2026-12-18 · gem.function gem.selection
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    yield* custom(
      "functions/select-" + label,
      fn + " " + choice,
      q,
      [first, second],
      [[first], [second]],
      argumentsProof,
      { usage: count(110, 31, 30) },
    );
  }
  for (const mode of ["AUTO", "VALIDATED", "NONE"]) {
    // Sources checked 2026-12-18 · gem.selection
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    yield* simple(
      "functions/direct-" + mode,
      choice,
      body({ tools, toolConfig: settings(mode) }),
    );
  }
}

function* functionsAndChoicesClock(): Plan {
  for (const args of [undefined, {}]) {
    const clock = {
      functionCall: {
        id: "clock",
        name: noInput.name,
        ...(args ? { args } : {}),
      },
    };
    // Sources checked 2026-12-18 · gem.function
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    yield* custom(
      "functions/empty-" + (args ? "explicit" : "omitted"),
      fn,
      body({ tools }),
      [text("Checking times."), first, clock],
      [[text("Checking")], [text(" times.")], [first, clock]],
      live("Checking", signal("North", "arguments")),
    );
  }
  for (const name of ["a".repeat(128), "route:local.time-2_1"]) {
    // Sources checked 2026-12-18 · gem.function
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    yield* simple(
      "functions/name-" + name.length,
      fn,
      body({ tools: [{ functionDeclarations: [{ ...tool, name }] }] }),
    );
  }
  for (const [key, config] of Object.entries({
    autoList: settings("AUTO", names),
    noneList: settings("NONE", names),
    unknown: settings("ANY", ["missing"]),
  }))
    // Sources checked 2026-12-18 · gem.selection
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    yield* invalid(
      "functions/select-invalid-" + key,
      choice,
      body({ tools, toolConfig: config }),
      "Function selection is inconsistent with the declarations.",
    );
}

function* functionsAndChoicesStructuredSelection(): Plan {
  // Sources checked 2026-12-18 · gem.function gem.selection
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  yield* custom(
    "functions/structured-selection",
    fn + " " + choice,
    config(
      {
        responseMimeType: "application/json",
        responseJsonSchema: jsonSchema,
      },
      hydrogen,
      { tools: functions },
    ),
    [first, second],
    [[first], [second]],
    argumentsProof,
  );
  const structured = config(
    { responseMimeType: "application/json", responseJsonSchema: jsonSchema },
    hydrogen,
    {
      tools: functions,
      contents: signedHistory,
    },
  );
  // Sources checked 2026-12-18 · gem.function gem.schema
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* sample(
    "functions/structured-final",
    fn + " gem.schema",
    generate(structured, [
      '{"pier":4,',
      '"time":"09:35",',
      '"overnight":false}',
    ]),
    geminiAPI,
  );
}

function* history(): Plan {
  const request = (...contents: Obj[]) => body({ tools: functions, contents });
  const one = [start, assistant(first), visitor(north)];
  const successive = [assistant(third), visitor(east)];
  const open = call("call-09", "North");
  for (const [name, contents] of Object.entries({
    one,
    parallel: signedHistory,
    sequential: [...one, ...successive],
    mixed: [...signedHistory, ...successive],
    previous: [
      start,
      assistant(open),
      visitor(north),
      assistant(text("09:35")),
      follow,
      ...successive,
    ],
    withText: [start, assistant(text("Let me check."), first), visitor(north)],
    opaque: [
      start,
      assistant(first),
      visitor(
        result("call-09", { output: { raw: [1, false, null, "船"] }, Seq: 0 }),
      ),
    ],
  }))
    // Sources checked 2026-12-18 · gem.function gem.signature.tools
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    // https://aistudio.google.com/docs/thought-signatures?generate-content=true
    yield* simple(
      "functions/history-" + name,
      fn + " " + signature,
      request(...contents),
      {
        usage: count(312, 15, 43),
      },
    );
  // Sources checked 2026-12-18 · gem.function gem.signature.tools
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  // https://aistudio.google.com/docs/thought-signatures?generate-content=true
  yield* simple(
    "functions/history-reversed-by-id",
    fn + " " + signature,
    request(compare, bothCalls, visitor(south, north)),
    {},
    "The provider accepts reversed results matched by call ID. Both calls precede both results.",
  );
  for (const thoughtSignature of [
    "context_engineering_is_the_way_to_go",
    "skip_thought_signature_validator",
  ]) {
    // Sources checked 2026-12-18 · gem.signature.tools
    // https://aistudio.google.com/docs/thought-signatures?generate-content=true
    yield* simple(
      "functions/migrate-" + thoughtSignature,
      signature,
      request(start, assistant({ ...open, thoughtSignature }), visitor(north)),
      {},
      "Only this imported history uses the literal documented placeholder.",
    );
  }
  const laterUnsigned = { functionCall: third.functionCall };
  for (const [name, contents] of Object.entries({
    absent: [start, assistant(open), visitor(north)],
    wrongPart: [start, assistant(text("Ready", signed), open), visitor(north)],
    wrongCall: [
      compare,
      assistant(open, { ...second, ...signed }),
      bothReplies,
    ],
    interleaved: [
      compare,
      assistant(first),
      visitor(north),
      assistant(second),
      visitor(south),
    ],
    missingFirst: [start, assistant(open), visitor(north), ...successive],
    missingSecond: [...one, assistant(laterUnsigned), visitor(east)],
    wrongId: [start, assistant(first), visitor(result("not-call-09"))],
    duplicate: [compare, bothCalls, visitor(north, north)],
    missingName: [
      start,
      assistant(first),
      visitor({
        functionResponse: { id: "call-09", response: { output: "09:35" } },
      }),
    ],
    wrongName: [
      start,
      assistant(first),
      visitor({
        functionResponse: { ...north.functionResponse, name: "other" },
      }),
    ],
    count: [compare, bothCalls, visitor(north)],
    dangling: [start, visitor(north)],
  }))
    // Sources checked 2026-12-18 · gem.signature.tools
    // https://aistudio.google.com/docs/thought-signatures?generate-content=true
    yield* invalid(
      "functions/history-invalid-" + name,
      signature,
      request(...contents),
      "Invalid function response sequence or missing thought signature.",
    );
  // Sources checked 2026-12-18 · gem.function gem.signature.tools
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  // https://aistudio.google.com/docs/thought-signatures?generate-content=true
  yield* custom(
    "functions/duplicate-name",
    fn + " " + signature,
    request(...signedHistory),
    [third, call("call-12", "West")],
    [[third], [call("call-12", "West")]],
    live(signal("East", "arguments"), signal("West", "arguments")),
  );
}

const ref = ($ref: string) => ({ $ref });
const picture = {
  inlineData: { ...board.inlineData, displayName: "north.png" },
};
const raw = (name: string, mime: string, data: string) => ({
  inlineData: { mimeType: mime, displayName: name, data },
});
const file = (name: string, mime: string, id: string) => ({
  fileData: { ...remote(mime, id).fileData, displayName: name },
});

function* multimodal(): Plan {
  const withAssets = (output: Obj, ...parts: Obj[]) =>
    body(
      {
        tools: functions,
        contents: [
          start,
          assistant(first),
          visitor(result("call-09", output, parts)),
        ],
      },
      flash,
    );
  const records = [
    { ...picture, ...res("HIGH") },
    raw("south.jpg", "image/jpeg", jpeg),
    raw("east.webp", "image/webp", webp),
    {
      ...document,
      ...res("MEDIUM"),
      inlineData: { ...document.inlineData, displayName: "routes.pdf" },
    },
    {
      ...sheet,
      ...res("HIGH"),
      fileData: { ...sheet.fileData, displayName: "times.xlsx" },
    },
    file(
      "notes.pptx",
      "application/vnd.openxmlformats-officedocument.presentationml.presentation",
      "slides",
    ),
    raw("ferry.txt", "text/plain", b64("north pier at 09:35")),
    {
      ...file("speaker.wav", "audio/wav", "announce"),
      audioMetadata: { startOffset: "0s", endOffset: "4s" },
    },
  ];
  // Sources checked 2026-12-18 · gem.tool.media
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  yield* simple(
    "functions/files-many",
    media,
    withAssets(
      {
        ok: true,
        refs: [
          "times.xlsx",
          "south.jpg",
          "routes.pdf",
          "speaker.wav",
          "notes.pptx",
          "north.png",
          "east.webp",
          "ferry.txt",
        ].map(ref),
      },
      ...records,
    ),
  );
  // Sources checked 2026-12-18 · gem.tool.media
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  yield* simple(
    "functions/files-unreferenced",
    media,
    withAssets({ status: "ok" }, board, inline("text/plain", b64("Ticket 1"))),
  );
  const recording = {
    fileData: { ...video.fileData, displayName: "recording.mp4" },
    mediaProcessing: "AGENTIC",
  };
  // Sources checked 2026-12-18 · gem.tool.media
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  yield* simple(
    "functions/files-video-trim",
    media,
    withAssets(
      { clip: ref("recording.mp4") },
      { ...recording, mediaProcessing: "STATIC", ...layers },
    ),
  );
  const clip = withAssets({ clip: ref("recording.mp4") }, recording);
  const answer = [text("At"), text(" 09:35.", signed)];
  // Sources checked 2026-12-18 · gem.tool.media gem.media.agentic
  // https://aistudio.google.com/docs/function-calling?generate-content=true
  // https://aistudio.google.com/docs/video-understanding?generate-content=true
  yield* custom(
    "functions/files-video",
    media + " gem.media.agentic",
    clip,
    [...navigation, ...answer],
    [[navigation[0]], [navigation[1]], [answer[0]], [answer[1]]],
    live("At", "09:35"),
  );
  for (const [key, q] of Object.entries({
    ambiguous: withAssets({ image: ref("north.png") }, picture, picture),
    missing: withAssets({ image: ref("lost.png") }, picture),
    duplicate: withAssets(
      { a: ref("north.png"), b: ref("north.png") },
      picture,
    ),
    unsupported: withAssets(
      {},
      raw("ferry.zip", "application/zip", b64("fixture")),
    ),
    both: withAssets({}, { ...picture, ...video }),
  }))
    // Sources checked 2026-12-18 · gem.tool.media
    // https://aistudio.google.com/docs/function-calling?generate-content=true
    yield* invalid(
      "functions/files-invalid-" + key,
      media,
      q,
      key === "unsupported"
        ? "contents[2].parts[0].functionResponse.parts[0].inlineData.mimeType: expected a supported image, document, audio or video type."
        : "Invalid functionResponse.parts or reference.",
    );
}

export function* functionCases(): Plan {
  yield* functionsAndChoices();
  yield* history();
  yield* multimodal();
}
