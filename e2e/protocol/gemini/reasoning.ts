import { live, signal, type Obj } from "../contract";
import type { Plan } from "../examples";
import { gemini, geminiAPI, generate } from "../fixtures/gemini";
import { b64 } from "../fixtures/media";
import {
  assistant,
  body,
  carbon,
  config,
  count,
  custom,
  flash,
  follow,
  hydrogen,
  invalid,
  legacy,
  lite,
  neon,
  onlyStreams,
  pieces,
  proof,
  sample,
  signed,
  simple,
  six,
  start,
  text,
} from "./common";

export const schema = {
  type: "OBJECT",
  title: "Departure",
  description: "A sample timetable.",
  example: { pier: 4, time: "09:35", overnight: false },
  minProperties: "3",
  maxProperties: "4",
  required: ["time", "pier", "overnight"],
  propertyOrdering: ["pier", "time", "overnight", "fare"],
  properties: {
    time: {
      type: "STRING",
      minLength: "5",
      maxLength: "5",
      pattern: "^[0-2][0-9]:[0-5][0-9]$",
    },
    pier: {
      type: "INTEGER",
      format: "int32",
      minimum: 1,
      maximum: 9,
      default: 4,
    },
    overnight: { type: "BOOLEAN", nullable: false },
    fare: {
      type: "ARRAY",
      minItems: "1",
      maxItems: "2",
      items: {
        anyOf: [{ type: "NUMBER", format: "double" }, { type: "NULL" }],
      },
    },
  },
};
export const jsonSchema = {
  type: "object",
  properties: {
    pier: { type: "integer", enum: [3, 4, 5] },
    time: { type: "string", pattern: "^\\d\\d:\\d\\d$" },
    overnight: { type: "boolean" },
    fare: {
      type: "array",
      items: { type: ["number", "null"] },
      minItems: 1,
      maxItems: 2,
    },
  },
  required: ["pier", "time", "overnight"],
  additionalProperties: false,
};
const fragments = [
  '{"pier":4,',
  '"time":"09:35",',
  '"overnight":false,"fare":[2.5,null]}',
];
const tag = "gem.format gem.schema";
const json = "application/json";

function* structures(): Plan {
  const formats = {
    openapi: { responseMimeType: json, responseSchema: schema },
    schema: { responseMimeType: json, responseJsonSchema: jsonSchema },
    modal: {
      responseFormat: {
        text: { mimeType: "APPLICATION_JSON", schema: jsonSchema },
      },
    },
    formatOnly: { responseFormat: { text: { mimeType: "APPLICATION_JSON" } } },
    mime: { responseMimeType: json },
  };
  for (const [name, settings] of Object.entries(formats)) {
    // Sources checked 2026-12-18 · gem.format gem.schema
    // https://aistudio.google.com/docs/structured-output?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* sample(
      "format/" + name,
      tag,
      generate(config(settings), fragments, { fragment: true }),
    );
  }
  // Sources checked 2026-12-18 · gem.format
  // https://aistudio.google.com/docs/structured-output?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* simple(
    "format/text",
    "gem.format",
    config({ responseMimeType: "text/plain" }),
  );
  // Sources checked 2026-12-18 · gem.format
  // https://aistudio.google.com/docs/structured-output?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* simple(
    "format/modal-text",
    "gem.format",
    config({ responseFormat: { text: { mimeType: "TEXT_PLAIN" } } }),
  );
  // Sources checked 2026-12-18 · gem.format gem.schema
  // https://aistudio.google.com/docs/structured-output?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* sample(
    "format/enum",
    tag,
    generate(
      config(
        {
          responseMimeType: "text/x.enum",
          responseSchema: {
            type: "STRING",
            format: "enum",
            enum: ["North pier", "South pier", "West pier"],
          },
        },
        legacy,
      ),
      ["North", " pier"],
    ),
  );
  yield* structuresFormatJson();
}

function* structuresFormatJson(): Plan {
  const ref = {
    type: "object",
    properties: { destination: { $ref: "#/$defs/Location" } },
    required: ["destination"],
    $defs: { Location: { type: "string", enum: ["north", "east"] } },
  };
  const { $defs, ...branch } = ref;
  const shapes = {
    optionalRecursive: {
      ...ref,
      properties: {
        ...ref.properties,
        transfer: { $ref: "#" },
        at: { type: "string", format: "date-time" },
        route: {
          type: "array",
          prefixItems: [{ type: "string" }, { type: "number" }],
        },
      },
    },
    reference: ref,
    any: { $defs, anyOf: [branch, { type: "null" }] },
    one: { $defs, oneOf: [branch, { type: "string" }] },
    sibling: { ...ref, oneOf: [{ type: "object" }] },
    all: { ...ref, allOf: [{ type: "object" }] },
    dictionary: { type: "object", additionalProperties: { type: "string" } },
  };
  for (const [label, value] of Object.entries(shapes)) {
    // Sources checked 2026-12-18 · gem.format gem.schema
    // https://aistudio.google.com/docs/structured-output?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* sample(
      "format/json-" + label,
      tag,
      generate(config({ responseMimeType: json, responseJsonSchema: value }), [
        '{"destination":',
        '"north"}',
      ]),
      geminiAPI,
      "Some constraints are advisory to the model. The transport must preserve the source schema.",
    );
  }
  const nested = {
    type: "OBJECT",
    properties: {
      rows: { type: "ARRAY", items: schema },
      local: { type: "STRING", nullable: true },
    },
    propertyOrdering: ["local", "rows"],
    required: ["rows"],
  };
  // Sources checked 2026-12-18 · gem.format gem.schema gem.proto
  // https://aistudio.google.com/docs/structured-output?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  // https://protobuf.dev/programming-guides/json/
  yield* sample(
    "format/nested",
    tag + " gem.proto",
    generate(config({ responseMimeType: json, responseSchema: nested }), [
      '{"local":null,"rows":[',
      ...fragments,
      "]}",
    ]),
  );
  for (const [label, value] of Object.entries({
    combination: {
      responseMimeType: json,
      responseJsonSchema: jsonSchema,
      responseSchema: schema,
    },
    missingMime: { responseSchema: schema },
    missingJsonMime: { responseJsonSchema: jsonSchema },
    invalidMime: { responseMimeType: "text/plain", responseSchema: schema },
    plainSchema: {
      responseFormat: { text: { mimeType: "TEXT_PLAIN", schema: jsonSchema } },
    },
  }))
    // Sources checked 2026-12-18 · gem.format
    // https://aistudio.google.com/docs/structured-output?generate-content=true
    // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
    yield* invalid(
      "format/bad-" + label,
      "gem.format",
      config(value),
      "Incompatible output schema and MIME fields.",
    );
}

const thought = (text: string) => ({ thought: true, text });
const signedClosing = text("", signed);
const thoughts = [thought("Review the"), thought(" printed time.")];

function thinking(body: Obj) {
  return gemini(
    body,
    [thought("Review the printed time."), text(pieces.join("")), signedClosing],
    [
      [thoughts[0]],
      [thoughts[1]],
      [text(pieces[0])],
      [text(pieces[1])],
      [signedClosing],
    ],
    live(signal("Review", "reasoning"), signal("printed", "reasoning")),
    { usage: count(47, 9, 112) },
  );
}

function* reasoning(): Plan {
  const levels = ["LOW", "MEDIUM", "HIGH"];
  const short = ["MINIMAL", ...levels];
  const long = [...levels, "XHIGH"];
  const ranges: Record<string, string[]> = {
    [hydrogen]: long,
    [neon]: long,
    [carbon]: levels,
    [flash]: levels,
    [six]: short,
    [lite]: short,
    "gemini-3.1-pro-preview": levels,
    "gemini-3.1-flash-lite": short,
    "gemini-3-flash-preview": short,
    "gemini-3-pro-preview": ["LOW", "HIGH"],
    "gemini-robotics-er-2-preview": short,
  };
  for (const [model, values] of Object.entries(ranges)) {
    for (const thinkingLevel of ["MINIMAL", ...levels, "XHIGH", "MAX"]) {
      const name = "thinking/" + model + "-" + thinkingLevel;
      const q = config(
        { thinkingConfig: { thinkingLevel, includeThoughts: true } },
        model,
      );
      if (values.includes(thinkingLevel)) {
        // Sources checked 2026-12-18 · gem.think.level gem.signature
        // https://aistudio.google.com/docs/thinking?generate-content=true
        // https://aistudio.google.com/docs/whats-new-gemini-4-neon?generate-content=true
        // https://aistudio.google.com/docs/thought-signatures?generate-content=true
        yield* sample(
          name,
          "gem.think.level gem.signature",
          thinking(q),
          geminiAPI,
          "Model-specific thinking profile from the levels table. Preview aliases may be historical.",
        );
      } else
        // Sources checked 2026-12-18 · gem.think.level
        // https://aistudio.google.com/docs/thinking?generate-content=true
        // https://aistudio.google.com/docs/whats-new-gemini-4-neon?generate-content=true
        yield* invalid(
          name,
          "gem.think.level",
          q,
          "Unsupported thinking level on the selected model.",
        );
    }
  }
  for (const model of [hydrogen, neon, carbon, "gemini-3.5-flash"]) {
    // Sources checked 2026-12-18 · gem.think.level
    // https://aistudio.google.com/docs/thinking?generate-content=true
    // https://aistudio.google.com/docs/whats-new-gemini-4-neon?generate-content=true
    yield* simple(
      "thinking/old-budget-" + model,
      "gem.think.level",
      config({ thinkingConfig: { thinkingBudget: 1024 } }, model),
      { usage: count(46, 9, 251) },
      "A deprecated budget alone maps to a supported level. Do not rewrite it in transit.",
    );
    // Sources checked 2026-12-18 · gem.think.level
    // https://aistudio.google.com/docs/thinking?generate-content=true
    // https://aistudio.google.com/docs/whats-new-gemini-4-neon?generate-content=true
    yield* invalid(
      "thinking/budget-and-level-" + model,
      "gem.think.level",
      config(
        {
          thinkingConfig: { thinkingLevel: "LOW", thinkingBudget: 1024 },
        },
        model,
      ),
      "Choose one thinking control.",
    );
  }
  yield* reasoningThinkingBudget();
}

function* reasoningThinkingBudget(): Plan {
  for (const thinkingBudget of [-1, 0, 512, 1024, 24576]) {
    const includeThoughts = thinkingBudget > 0;
    const q = config(
      { thinkingConfig: { thinkingBudget, includeThoughts } },
      legacy,
    );
    if (includeThoughts) {
      // Sources checked 2026-12-18 · gem.think.budget
      // https://aistudio.google.com/docs/thinking?generate-content=true
      yield* custom(
        "thinking/budget-" + thinkingBudget,
        "gem.think.budget",
        q,
        [thought("Read the board."), text("North 09:35.")],
        [[thought("Read")], [thought(" the board.")], [text("North 09:35.")]],
        live(signal("Read", "reasoning"), "North"),
        { usage: count(66, 8, 161) },
      );
    } else {
      // Sources checked 2026-12-18 · gem.think.budget
      // https://aistudio.google.com/docs/thinking?generate-content=true
      yield* simple(
        "thinking/budget-" + thinkingBudget,
        "gem.think.budget",
        q,
        {
          usage: count(35, 9, thinkingBudget ? 58 : 0),
        },
      );
    }
  }
  for (const thinkingBudget of [-2, 1, 511, 24577])
    // Sources checked 2026-12-18 · gem.think.budget
    // https://aistudio.google.com/docs/thinking?generate-content=true
    yield* invalid(
      "thinking/reject-budget-" + thinkingBudget,
      "gem.think.budget",
      config({ thinkingConfig: { thinkingBudget } }, legacy),
      "Budget outside the model range.",
    );
  // Sources checked 2026-12-18 · gem.think.budget
  // https://aistudio.google.com/docs/thinking?generate-content=true
  yield* invalid(
    "thinking/old-level",
    "gem.think.budget",
    config({ thinkingConfig: { thinkingLevel: "HIGH" } }, legacy),
    "Use a token budget for this model.",
  );
  const brief = config({
    maxOutputTokens: 64,
    thinkingConfig: { thinkingLevel: "HIGH", includeThoughts: false },
  });
  // Sources checked 2026-12-18 · gem.think.level gem.finish
  // https://aistudio.google.com/docs/thinking?generate-content=true
  // https://aistudio.google.com/docs/whats-new-gemini-4-neon?generate-content=true
  // https://generativelanguage.googleapis.com/$discovery/rest?version=v1beta
  yield* custom(
    "thinking/no-visible-output",
    "gem.think.level gem.finish",
    brief,
    [text("")],
    [[text("")]],
    { control: "no-output" },
    { finish: "MAX_TOKENS", usage: count(117, 0, 64) },
  );
  // Sources checked 2026-12-18 · gem.think.level
  // https://aistudio.google.com/docs/thinking?generate-content=true
  // https://aistudio.google.com/docs/whats-new-gemini-4-neon?generate-content=true
  yield* simple(
    "thinking/hidden",
    "gem.think.level",
    config({
      thinkingConfig: { includeThoughts: false, thinkingLevel: "LOW" },
    }),
    { usage: count(144, 9, 34) },
  );
  // Sources checked 2026-12-18 · gem.think.level gem.signature
  // https://aistudio.google.com/docs/thinking?generate-content=true
  // https://aistudio.google.com/docs/whats-new-gemini-4-neon?generate-content=true
  // https://aistudio.google.com/docs/thought-signatures?generate-content=true
  yield* simple(
    "thinking/summary-unavailable",
    "gem.think.level gem.signature",
    config({ thinkingConfig: { includeThoughts: true, thinkingLevel: "LOW" } }),
    { usage: count(52, 9, 31) },
  );
  const thoughtOnly = thinking(
    body({
      generationConfig: {
        thinkingConfig: { includeThoughts: true, thinkingLevel: "HIGH" },
      },
    }),
  );
  // Sources checked 2026-12-18 · gem.signature gem.stream
  // https://aistudio.google.com/docs/thought-signatures?generate-content=true
  // https://aistudio.google.com/api-reference/generate-content/stream-generate-content
  yield* onlyStreams("thinking/signed-final", "gem.signature gem.stream", {
    ...thoughtOnly,
    gate: proof,
  });
}

function* signatures(): Plan {
  const sig = b64("third-turn-signature");
  const early = text("Read the schedule.", { thoughtSignature: sig });
  const phrase = [text("Pier four."), text(" Next at 09:35.")];
  for (const [tag, prior] of Object.entries({
    terminal: [...phrase, signedClosing],
    inText: [phrase[0], { ...phrase[1], ...signed }],
    independent: [early, ...phrase, signedClosing],
    absent: phrase,
  }))
    // Sources checked 2026-12-18 · gem.signature
    // https://aistudio.google.com/docs/thought-signatures?generate-content=true
    yield* simple(
      "signature/" + tag,
      "gem.signature",
      body({ contents: [start, assistant(...prior), follow] }),
    );
  const before = { type: "function", name: "departure" };
  const request = config(
    { thinkingConfig: { thinkingBudget: 512, includeThoughts: true } },
    legacy,
    {
      tools: [
        {
          functionDeclarations: [
            { name: before.name, description: "Fetch time." },
          ],
        },
      ],
    },
  );
  const call = { functionCall: { name: before.name, args: {} } };
  const initial = { ...thoughts[0], ...signed };
  // Sources checked 2026-12-18 · gem.signature
  // https://aistudio.google.com/docs/thought-signatures?generate-content=true
  yield* custom(
    "signature/legacy-head",
    "gem.signature",
    request,
    [initial, thoughts[1], call],
    [[initial], [thoughts[1]], [call]],
    live(signal("Review", "reasoning"), signal("printed", "reasoning")),
    { usage: count(100, 7, 80) },
  );
  const unsigned = { ...thoughts[0] };
  for (const [tag, head] of Object.entries({
    replay: initial,
    optional: unsigned,
  })) {
    // Sources checked 2026-12-18 · gem.signature
    // https://aistudio.google.com/docs/thought-signatures?generate-content=true
    yield* simple("signature/legacy-" + tag, "gem.signature", {
      ...request,
      contents: [
        start,
        assistant(head, thoughts[1], call),
        {
          role: "user",
          parts: [
            {
              functionResponse: {
                name: before.name,
                response: { time: "09:35" },
              },
            },
          ],
        },
      ],
    });
  }
}

export function* geminiReasoning(): Plan {
  yield* structures();
  yield* reasoning();
  yield* signatures();
}
