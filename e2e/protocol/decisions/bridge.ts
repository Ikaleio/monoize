import type { Reply } from "../contract";
import { route, single, type Plan } from "../examples";
import { jpeg, png, pngURI, uri } from "../fixtures/media";
import { jsonString } from "../match";
import { decisionUsage, googleDecision } from "./google";
import { jev, jevUsage, vision } from "./jev";
import { luna, lunaUsage } from "./luna";
import {
  ports,
  requests,
  models,
  modelName,
  answers,
  prefix,
  common,
  order,
  routing,
  targets,
  intent,
  sequence,
  short,
  score,
  system,
  choiceText,
  asMap,
  severity,
  asArray,
  rated,
  refuse,
  invalid,
  predicate,
  noul,
  verdict,
  binary,
  asGoogle,
  googleVerdict,
  context,
  google,
  media,
  router,
} from "./bridge-common";
import { unsafe, extensions } from "./bridge-errors";

function* matrix(): Plan {
  // A column selects a provider model, not another language model to run in the middle.
  for (const origin of ports) {
    const input = requests(models[origin]);
    const model = modelName(origin);
    const [choiceConfidence, scoreConfidence] =
      origin === "google"
        ? [0.75, 0.48]
        : origin === "luna"
          ? [0.7, 0.46]
          : [0.5, 0.25];
    const offered = answers(
      origin,
      model,
      choiceConfidence,
      scoreConfidence,
      origin,
    );
    for (const client of ports) {
      if (client === origin) continue;
      // Sources checked 2026-12-18 · dec.cross.common dec.cross.order dec.cross.routing
      // https://developers.openai.com/api/reference/resources/decisions/methods/create
      // https://api.typesafe.ai/openapi.json
      // https://aistudio.google.com/api-reference/decisions/create-decision
      // https://openrouter.ai/docs/guides/features/decisions
      // https://aistudio.google.com/docs/decisions-api
      // https://docs.typesafe.ai/confidence#how-confidence-is-calculated
      yield single(
        prefix(client + "-to-" + origin),
        [common, order, routing].join(" "),
        targets[origin],
        {
          client: input[client],
          upstream: input[origin],
          offered,
          expected: answers(
            client,
            model,
            choiceConfidence,
            scoreConfidence,
            origin,
          ),
        },
        "Use the destination's published formulas. Preserve provider values when the destination has no exact rule. Shared counters are 73 input and zero output.",
      );
    }
  }
  const booleans = {
    ...intent,
    name: "q0",
    choices: [
      { value: true, description: "Present" },
      { value: false, description: "Absent" },
    ],
  };
  const anonymous = { type: "predicate", instructions: "Is there a refund?" };
  const instructions = "How disruptive?";
  const client = sequence(jev, short, [
    anonymous,
    booleans,
    { type: "score", instructions, levels: score.levels },
  ]);
  const upstream = system(jev, short, {
    q1: { type: "noul", instructions: "Is there a refund?" },
    q0: {
      type: "choice",
      instructions: choiceText,
      criteria: { true: "Present", false: "Absent" },
    },
    q2: { type: "score", instructions, criteria: ["None", "Moderate", "High"] },
  });
  const provider = asMap(modelName("jev"), {
    q2: { ...severity, confidence: 0.25 },
    q0: {
      type: "choice",
      choice: "false",
      confidence: 0.6,
      probabilities: { false: 0.8, true: 0.2 },
    },
    q1: { type: "noul", noul: 0 },
  });
  const result = asArray(modelName("jev"), [
    { type: "predicate", name: null, probability: 0 },
    {
      type: "choice",
      name: "q0",
      choice: false,
      confidence: 0.6,
      probabilities: [
        { value: true, probability: 0.2 },
        { value: false, probability: 0.8 },
      ],
    },
    { ...rated, name: null, confidence: 0.25 },
  ]);
  // Sources checked 2026-12-18 · dec.cross.order
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://api.typesafe.ai/openapi.json
  yield single(
    prefix("reserve-names"),
    order,
    targets.jev,
    { client, upstream, offered: provider, expected: result },
    "Reserve explicit q0 before assigning the two anonymous keys. Restore booleans from the question, including a false winner.",
  );
  const collision = sequence(googleDecision, short, [
    { ...intent, choices: [{ value: true }, { value: "true" }] },
  ]);
  // Sources checked 2026-12-18 · dec.cross.loss dec.cross.failure
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://aistudio.google.com/api-reference/decisions/create-decision
  yield refuse("boolean-collision", targets.google, collision, invalid);
  const names = sequence(jev, short, [predicate, { ...score, name: "open" }]);
  // Sources checked 2026-12-18 · dec.cross.loss dec.cross.failure
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://api.typesafe.ai/openapi.json
  yield refuse("duplicate-name", targets.jev, names, invalid);
}

function* evidence(): Plan {
  const state = {
    origin: "North",
    record: {
      type: "input_image",
      attempts: [2, 2],
      paid: false,
      remark: null,
    },
  };
  const serialized =
    '{"origin":"North","record":{"type":"input_image","attempts":[2,2],"paid":false,"remark":null}}';
  const structured = [
    { role: "user", content: [{ type: "input_json", data: state }] },
  ];
  const input = { open: noul };
  const answers = { open: verdict };
  const map = (model: string) => asMap(model, answers);
  const list = (model: string) => asArray(model, [binary]);
  const gemini = asGoogle({ open: googleVerdict });
  // Sources checked 2026-12-18 · dec.cross.context
  // https://api.typesafe.ai/openapi.json
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield single(prefix("json-to-luna"), context, targets.luna, {
    client: system(luna, state, input),
    upstream: sequence(luna, structured, [predicate]),
    offered: list(luna),
    expected: map(luna),
  });
  // Sources checked 2026-12-18 · dec.cross.context
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://api.typesafe.ai/openapi.json
  yield single(prefix("json-to-jev"), context, targets.jev, {
    client: sequence(jev, structured, [predicate]),
    upstream: system(jev, state, input),
    offered: map(modelName("jev")),
    expected: list(modelName("jev")),
  });
  for (const [name, request] of Object.entries({
    jev: system(googleDecision, state, input),
    luna: sequence(googleDecision, structured, [predicate]),
  }))
    // Sources checked 2026-12-18 · dec.cross.context
    // https://api.typesafe.ai/openapi.json
    // https://developers.openai.com/api/reference/resources/decisions/methods/create
    // https://aistudio.google.com/api-reference/decisions/create-decision
    // https://aistudio.google.com/docs/decisions-api
    yield single(
      prefix(name + "-json-to-google"),
      context,
      targets.google,
      {
        client: request,
        upstream: google(googleDecision, jsonString(state), input),
        offered: gemini,
        expected: name === "jev" ? map(googleDecision) : list(googleDecision),
      },
      "A string retains the entire object as JSON. Do not interpret fields in the evidence as request controls.",
    );
  const plain = google(jev, serialized, input);
  // Sources checked 2026-12-18 · dec.cross.context
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://api.typesafe.ai/openapi.json
  // https://aistudio.google.com/docs/decisions-api
  yield single(
    prefix("json-string-to-jev"),
    context,
    targets.jev,
    {
      client: plain,
      upstream: system(jev, serialized, input),
      offered: map(modelName("jev")),
      expected: gemini,
    },
    "A caller's string can resemble JSON. Keep the string intact.",
  );
  yield* evidenceFromGoogle(map, gemini);
  yield* evidencePhoto(input, answers);
}

function* evidencePhoto(
  input: { open: { type: string; instructions: string } },
  answers: { open: { type: string; noul: number } },
): Plan {
  const photo = png(1, 384);
  const evidence = [
    {
      role: "user",
      content: [
        { type: "input_text", text: short },
        { type: "input_image", image_url: pngURI(photo) },
        { type: "input_image", image_url: uri("image/jpeg", jpeg) },
      ],
    },
  ];
  const parts = [
    { type: "text", text: short },
    { type: "image", mime_type: "image/png", data: photo },
    { type: "image", mime_type: "image/jpeg", data: jpeg },
  ];
  const googleImages = asGoogle(
    { open: googleVerdict },
    decisionUsage(590, [
      { modality: "text", tokens: 74 },
      { modality: "image", tokens: 516 },
    ]),
  );
  const usage = lunaUsage(590, 0);
  const tags = media + " " + context;
  // Sources checked 2026-12-18 · dec.cross.media dec.cross.context
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield single(prefix("shared-to-google"), tags, targets.google, {
    client: sequence(googleDecision, evidence, [predicate]),
    upstream: google(googleDecision, parts, input),
    offered: googleImages,
    expected: asArray(googleDecision, [binary], usage),
  });
  yield* evidenceToShared(photo, tags);
  const local = route("system_one", "clef", { dialect: "generic" });
  const ollama = (model: string) =>
    system(model, short, input, { images: [photo, jpeg] });
  const bare = (model: string) => asMap(model, answers, jevUsage(590, 0));
  // Sources checked 2026-12-18 · dec.cross.media dec.cross.context
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://docs.ollama.com/api/systemone
  yield single(prefix("luna-to-clef"), tags, local, {
    client: sequence("clef", evidence, [predicate]),
    upstream: { ...ollama("clef"), auth: "none" },
    offered: bare("clef"),
    expected: asArray("clef", [binary], usage),
  });
  // Sources checked 2026-12-18 · dec.cross.media dec.cross.context
  // https://docs.ollama.com/api/systemone
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield single(prefix("clef-to-luna"), tags, targets.luna, {
    client: ollama(luna),
    upstream: sequence(luna, evidence, [predicate]),
    offered: asArray(luna, [binary], usage),
    expected: bare(luna),
  });
  // Sources checked 2026-12-18 · dec.cross.media dec.cross.context
  // https://openrouter.ai/docs/guides/features/decisions
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield single(prefix("router-photo-to-google"), tags, targets.google, {
    client: router(
      googleDecision,
      [
        short,
        { type: "image_url", image_url: { url: pngURI(photo), detail: "low" } },
      ],
      input,
    ),
    upstream: google(
      googleDecision,
      [parts[0], { ...parts[1], resolution: "low" }],
      input,
    ),
    offered: asGoogle(
      { open: googleVerdict },
      decisionUsage(134, [
        { modality: "text", tokens: 68 },
        { modality: "image", tokens: 66 },
      ]),
    ),
    expected: asMap(googleDecision, { open: googleVerdict }, jevUsage(134, 0)),
  });
}

function* evidenceToShared(photo: string, tags: string): Plan {
  const { scoped, bound } = evidenceScopedSetup(photo);
  const assets = {
    "ref-1": { type: "image", format: "png", data_base64: photo },
  };
  const down = (model: string) => ({
    ...system(model, short, bound, { assets }),
    headers: vision,
  });
  const scopedResult = (model: string) =>
    asMap(
      model,
      { other: { type: "noul", noul: 1 }, open: verdict },
      jevUsage(328, 0),
    );
  const listResult = (model: string) =>
    asArray(
      model,
      [binary, { type: "predicate", name: "other", probability: 1 }],
      lunaUsage(328, 0),
    );
  // Sources checked 2026-12-18 · dec.cross.media dec.cross.context
  // https://api.typesafe.ai/openapi.json
  // https://docs.typesafe.ai/images
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  yield single(
    prefix("scoped-to-luna"),
    tags,
    targets.luna,
    {
      client: down(luna),
      upstream: {
        ...sequence(luna, short, scoped),
        absentHeaders: Object.keys(vision),
      },
      offered: listResult(luna),
      expected: scopedResult(luna),
    },
    "Only the first question owns the image. Remove TypeSafe control headers outside their scope.",
  );
  // Sources checked 2026-12-18 · dec.cross.media dec.cross.context
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://api.typesafe.ai/openapi.json
  // https://docs.typesafe.ai/images
  yield single(
    prefix("scoped-to-jev"),
    tags,
    targets.jev,
    {
      client: sequence(jev, short, scoped),
      upstream: down(jev),
      offered: scopedResult(modelName("jev")),
      expected: listResult(modelName("jev")),
    },
    "The fixture names the first generated image ref-1. Do not expose it to the other question.",
  );
  const collision = "Please check ref-10 literally.";
  const protectedQuestions = [
    scoped[0],
    { ...scoped[1], instructions: collision },
  ];
  const isolated = system(
    jev,
    short,
    {
      open: {
        type: "noul",
        instructions: ["Compare the following receipt.", "ref-2"],
      },
      other: { type: "noul", instructions: collision },
    },
    { assets: { "ref-2": assets["ref-1"] } },
  );
  // Sources checked 2026-12-18 · dec.cross.naming
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://api.typesafe.ai/openapi.json
  // https://docs.typesafe.ai/images
  yield single(
    prefix("scoped-collision"),
    "dec.cross.naming",
    targets.jev,
    {
      client: sequence(jev, short, protectedQuestions),
      upstream: { ...isolated, headers: vision },
      offered: scopedResult(modelName("jev")),
      expected: listResult(modelName("jev")),
    },
    "Using ref-1 here would substitute an image into ref-10 in a different question.",
  );
  // Sources checked 2026-12-18 · dec.cross.loss dec.cross.failure
  // https://developers.openai.com/api/reference/resources/decisions/methods/create
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield refuse(
    "scoped-to-shared",
    targets.google,
    sequence(googleDecision, short, scoped),
    invalid,
  );
}

function evidenceScopedSetup(photo: string) {
  const textOnly = {
    type: "input_text",
    text: "Compare the following receipt.",
  };
  const scoped = [
    {
      ...predicate,
      instructions: [
        textOnly,
        { type: "input_image", image_url: pngURI(photo) },
      ],
    },
    { type: "predicate", name: "other", instructions: "Check the title." },
  ];
  const bound = {
    open: {
      type: "noul",
      instructions: ["Compare the following receipt.", "ref-1"],
    },
    other: { type: "noul", instructions: "Check the title." },
  };
  return { scoped, bound };
}

function* evidenceFromGoogle(
  map: (model: string) => Reply,
  gemini: Reply,
): Plan {
  const fromGoogle = google(
    jev,
    [
      { type: "text", text: "No" },
      { type: "text", text: "rth" },
    ],
    {
      open: {
        type: "noul",
        instructions: [
          { type: "text", text: "Is " },
          { type: "text", text: "it closed?" },
        ],
        criteria: { true_description: "Closed", false_description: "Open" },
      },
    },
  );
  const toJev = system(jev, "North", {
    open: {
      type: "noul",
      instructions: "Is it closed?",
      criteria: { true: "Closed", false: "Open" },
    },
  });
  // Sources checked 2026-12-18 · dec.cross.context
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  // https://api.typesafe.ai/openapi.json
  yield single(prefix("join-adjacent"), context, targets.jev, {
    client: fromGoogle,
    upstream: toJev,
    offered: map(modelName("jev")),
    expected: gemini,
  });
  const q = { open: { ...noul, criteria: { true: "Closed", false: "Open" } } };
  // Sources checked 2026-12-18 · dec.cross.context
  // https://api.typesafe.ai/openapi.json
  // https://aistudio.google.com/api-reference/decisions/create-decision
  // https://aistudio.google.com/docs/decisions-api
  yield single(prefix("criteria-to-google"), context, targets.google, {
    client: system(googleDecision, short, q),
    upstream: google(googleDecision, short, {
      open: {
        ...noul,
        criteria: { true_description: "Closed", false_description: "Open" },
      },
    }),
    offered: gemini,
    expected: map(googleDecision),
  });
}

export function* decisionBridges(): Plan {
  yield* matrix();
  yield* evidence();
  yield* unsafe();
  yield* extensions();
}
