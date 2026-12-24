import { gzipSync } from "node:zlib";
import {
  type Specimen,
  json,
  request,
  type Obj,
  type Reply,
  type Request,
  type Upload,
} from "../contract";
import { route, same, single, unimplemented, type Plan } from "../examples";
import { openaiError } from "../fixtures/errors";
import {
  animatedPNG,
  b64,
  fieldPart,
  filePart,
  gif2,
  jpeg,
  paddedPNG,
  png,
  webp,
} from "../fixtures/media";
import { matches } from "../match";

export const jev = "jev-latest";
export const jevPath = "/v1/systemone";
export const vision = { "typesafe-danger-zone-images": "true" };
const long = { "typesafe-danger-zone-long-context": "true" };
const stateTag = "dec.jev.state";
const choiceTag = "dec.jev.choice";
const scoreTag = "dec.jev.score";
const noulTag = "dec.jev.noul";
const images = "dec.jev.assets";
const boxes = "dec.jev.box";
const limits = "dec.jev.imageLimits";
const references = "dec.jev.references";
const files = "dec.jev.multipart";
const invalid = "dec.jev.errors";
const encoding = "dec.jev.encoding";
const compression = "dec.jev.compression";
const versions = "dec.jev.versions";
const amount = 1024 * 1024;
const evidence = "Ticket N27 appeared twice on the statement.";
const question = {
  type: "noul",
  instructions: "Is a duplicate charge likely?",
};
const questions = { duplicate: question };
const yes = { type: "noul", noul: 0.9856789012 };
const answer = { duplicate: yes };
export const jevUsage = (input_tokens = 42, output_tokens = 2) => ({
  input_tokens,
  output_tokens,
});
const make = (
  state: unknown = evidence,
  q: Obj = questions,
  extra: Obj = {},
) => ({
  model: jev,
  state,
  questions: q,
  ...extra,
});
const result = (
  answers: Obj = answer,
  usage = jevUsage(),
  model = "jev-1.14.0",
) => json({ model, answers, usage });
const bad = (detail: unknown, status = 400) => json({ detail }, status);
const tooBig = (what: string) => bad(what + " is too large.", 413);
const validation = (
  loc: (string | number)[],
  type: string,
  msg: string,
  extra: Obj = {},
) => bad([{ loc: ["body", ...loc], msg, type, ...extra }], 422);
function sample(
  id: string,
  tags: string,
  body: Obj | undefined,
  offered: Reply,
  options: Partial<Request> = {},
  reason?: string,
) {
  const query = request(jevPath, body, options);
  return single(
    "decision/jev/" + id,
    tags,
    route("system_one", String(body?.model ?? jev)),
    same(query, offered),
    reason,
  );
}
const debits = [
  { id: "000190", cents: 175 },
  { id: "000191", cents: 175 },
];
const item = {
  title: "北岸",
  notes: [null, 0, false, "\n", { time: "09:00" }],
  debits,
};
const routeChoice = {
  type: "choice",
  instructions: { field: "debits", consider: ["charge", "refund"] },
  criteria: {
    receipts: null,
    payments: { covers: ["duplicate", "late"], example: "debit" },
    other: ["timing", { route: null }],
  },
};
const selected = {
  type: "choice",
  choice: "payments",
  confidence: 0.71875,
  probabilities: { other: 0.125, payments: 0.8125, receipts: 0.0625 },
};
const urgency = {
  type: "score",
  instructions: ["How urgent?", { account: "daily" }],
  criteria: [
    "Low",
    { condition: "One charge", urgent: false },
    ["Duplicate", "Card lost"],
  ],
};
const rated = {
  type: "score",
  score: 1.375,
  confidence: 0.0625,
  probabilities: { "0": 0.125, "1": 0.375, "2": 0.5 },
  legend: {
    "0": "Low",
    "1": { condition: "One charge", urgent: false },
    "2": ["Duplicate", "Card lost"],
  },
};

function* decisions(): Plan {
  for (const [id, state] of Object.entries({
    text: evidence,
    object: item,
    array: [item, evidence, null, 3],
    empty: [],
    blank: {},
  }))
    // Sources checked 2026-12-18 · dec.jev.state
    // https://api.typesafe.ai/openapi.json
    yield sample("state/" + id, stateTag, make(state), result());
  const tags = [stateTag, noulTag, choiceTag, scoreTag].join(" ");
  // Sources checked 2026-12-18 · dec.jev.state dec.jev.noul dec.jev.choice dec.jev.score
  // https://api.typesafe.ai/openapi.json
  // https://docs.typesafe.ai/primitives/noul
  // https://docs.typesafe.ai/primitives/score
  yield sample(
    "structured",
    tags,
    make([evidence, item], {
      "route/pay#2": routeChoice,
      "noul:副本": {
        ...question,
        criteria: { true: { count: 2 }, false: ["authorization only"] },
      },
      "urgency.0": urgency,
      constructor: {
        type: "noul",
        instructions: null,
        criteria: { false: "No prior debit" },
      },
      ["__proto__"]: { type: "noul", instructions: [{ test: "Duplicate" }] },
    }),
    result(
      {
        "urgency.0": rated,
        "noul:副本": yes,
        "route/pay#2": selected,
        ["__proto__"]: { type: "noul", noul: 0 },
        constructor: { type: "noul", noul: 1 },
      },
      jevUsage(281, 19),
    ),
  );
  for (const [id, distribution, score, confidence] of [
    ["near", [0.625, 0.375, 0], 0.375, 0.4375],
    ["far", [0.625, 0, 0.375], 0.75, 0],
  ] as const)
    // Sources checked 2026-12-18 · dec.jev.concentration
    // https://docs.typesafe.ai/confidence#how-confidence-is-calculated
    // https://api.typesafe.ai/openapi.json
    yield sample(
      "spread/" + id,
      "dec.jev.concentration",
      make(item, { route: routeChoice, priority: urgency }),
      result({
        route: selected,
        priority: {
          ...rated,
          probabilities: { ...distribution },
          score,
          confidence,
        },
      }),
    );
  yield* decisionsNoul();
}

function* decisionsNoul(): Plan {
  for (const [name, config, p] of [
    [
      "no-instructions",
      { type: "noul", criteria: { true: "Two charges" } },
      0.5,
    ],
    ["null-criteria", { ...question, criteria: null }, 0.5],
    ["unqualified", question, 0],
    [
      "true",
      { ...question, criteria: { true: { example: "Two finalized debits." } } },
      1,
    ],
    [
      "false",
      { ...question, criteria: { false: ["A pending authorization."] } },
      0.01234567891234,
    ],
    [
      "both",
      {
        ...question,
        criteria: { true: "Conclusive proof.", false: "No evidence." },
      },
      0.4375,
    ],
    [
      "nullable",
      {
        type: "noul",
        instructions: { task: "Review." },
        criteria: { true: null, false: null },
      },
      0.25,
    ],
  ] as const)
    // Sources checked 2026-12-18 · dec.jev.noul
    // https://docs.typesafe.ai/primitives/noul
    yield sample(
      "noul/" + name,
      noulTag,
      make(evidence, { duplicate: config }),
      result({ duplicate: { type: "noul", noul: p } }),
    );
  for (const n of [0, 1, 2, 255, 256]) {
    const entries = Array.from({ length: n }, (_, i) => [
      "dock-" + i,
      i % 2 ? "Arrival " + i : null,
    ]);
    const criteria = Object.fromEntries(entries);
    const valid = n > 0 && n <= 255;
    const reply = valid
      ? result({
          dock: {
            type: "choice",
            choice: "dock-" + (n - 1),
            confidence: 1,
            probabilities: Object.fromEntries(
              entries.map(([key], i) => [key, i === n - 1 ? 1 : 0]),
            ),
          },
        })
      : validation(
          ["questions", "dock", "choice", "criteria"],
          n ? "too_long" : "too_short",
          "Invalid choice count.",
        );
    // Sources checked 2026-12-18 · dec.jev.choice
    // https://api.typesafe.ai/openapi.json
    yield sample(
      "choices/" + n,
      choiceTag,
      make(evidence, { dock: { type: "choice", criteria } }),
      reply,
    );
  }
  for (const n of [0, 1, 2, 10, 11]) {
    const criteria = Array.from({ length: n }, (_, i) => "Priority " + i);
    const reply =
      n > 0 && n <= 10
        ? result({
            level: {
              type: "score",
              score: n - 1,
              confidence: 1,
              legend: { ...criteria },
              probabilities: Object.fromEntries(
                criteria.map((_, i) => [String(i), i === n - 1 ? 1 : 0]),
              ),
            },
          })
        : validation(
            ["questions", "level", "score", "criteria"],
            n ? "too_long" : "too_short",
            "Invalid level count.",
          );
    // Sources checked 2026-12-18 · dec.jev.score
    // https://docs.typesafe.ai/primitives/score
    yield sample(
      "levels/" + n,
      scoreTag,
      make(evidence, {
        level: { type: "score", instructions: null, criteria },
      }),
      reply,
    );
  }
}

const place = "ref-29f4";
const badge = "ref-a8b0";
const scene = png(1, 512);
const locate = { type: "box", instructions: "Find the left panel." };
const location = {
  type: "box",
  box: { top: 0, left: 0, bottom: 1, right: 0.33203125 },
  confidence: null,
};
const photo = (data_base64: string, format = "png") => ({
  type: "image",
  format,
  data_base64,
});
const withFile = (asset: Obj, state: unknown = place, q: Obj = questions) =>
  make(state, q, { assets: { [place]: asset } });
const enabled = { headers: vision };
function* media(): Plan {
  const tags = [images, boxes, references, limits].join(" ");
  for (const [id, format, image] of [
    ["jpg", "jpg", jpeg],
    ["jpeg", "jpeg", jpeg],
    ["png", "png", scene],
  ] as const) {
    // Sources checked 2026-12-18 · dec.jev.assets
    // https://api.typesafe.ai/openapi.json
    yield sample(
      "image/" + id,
      images,
      withFile({ format, data_base64: image }),
      result(answer, jevUsage(380)),
      enabled,
    );
  }
  const compare = make(
    { board: place, matches: [place, "Verify " + place + " again"] },
    {
      [place]: {
        type: "choice",
        instructions: ["Which pattern?", { reference: badge }],
        criteria: {
          [badge]: ["Example", badge],
          blue: { example: place },
          other: null,
        },
      },
      matches: {
        type: "noul",
        instructions: "Compare " + place + " to " + badge + ".",
        criteria: {
          true: { reference: [badge] },
          false: "See " + place,
        },
      },
      match: {
        type: "score",
        criteria: [badge, { kind: "panel", reference: place }],
      },
      region: { ...locate, instructions: { target: badge, source: place } },
    },
    { assets: { [place]: photo(scene), [badge]: photo(jpeg, "jpg") } },
  );
  const mixed = result(
    {
      region: location,
      matches: yes,
      [place]: {
        type: "choice",
        choice: badge,
        confidence: 0.85,
        probabilities: { [badge]: 0.9, blue: 0.09, other: 0.01 },
      },
      match: {
        type: "score",
        score: 0.25,
        confidence: 0.5,
        legend: { "0": badge, "1": { kind: "panel", reference: place } },
        probabilities: { "0": 0.75, "1": 0.25 },
      },
    },
    jevUsage(7442, 18),
  );
  // Sources checked 2026-12-18 · dec.jev.assets dec.jev.box dec.jev.references dec.jev.imageLimits
  // https://api.typesafe.ai/openapi.json
  // https://docs.typesafe.ai/primitives/box
  // https://docs.typesafe.ai/images
  yield sample("image/scoped", tags, compare, mixed, enabled);
  // Sources checked 2026-12-18 · dec.jev.assets dec.jev.box dec.jev.references dec.jev.imageLimits
  // https://api.typesafe.ai/openapi.json
  // https://docs.typesafe.ai/primitives/box
  // https://docs.typesafe.ai/images
  yield sample("image/scoped-long", tags, compare, mixed, {
    headers: { ...vision, ...long },
  });
  yield* mediaImageOverlap();
}

function* mediaImageOverlap(): Plan {
  yield* mediaModels();
  // Sources checked 2026-12-18 · dec.jev.references
  // https://docs.typesafe.ai/images
  yield sample(
    "image/overlap",
    references,
    make(["cat", "category", "See category."], questions, {
      assets: { cat: photo(scene), category: photo(jpeg, "jpeg") },
    }),
    result(),
    enabled,
    "Retain overlapping references exactly. The provider resolves each use.",
  );
  for (const [id, w, h] of [
    ["min", 280, 280],
    ["max", 1568, 1568],
    ["portrait", 280, 1568],
    ["landscape", 1568, 280],
    ["short", 512, 279],
    ["narrow", 279, 512],
    ["wide", 1569, 280],
    ["tall", 280, 1569],
    ["area", 1569, 1569],
  ] as const)
    // Sources checked 2026-12-18 · dec.jev.imageLimits
    // https://docs.typesafe.ai/images
    yield sample(
      "pixels/" + id,
      limits,
      withFile(photo(png(3, w, h))),
      Math.max(w, h) > 1568
        ? tooBig("Image")
        : Math.min(w, h) < 280
          ? bad("Image edge too short.")
          : result(),
      enabled,
    );
  for (const [id, asset] of Object.entries({
    whitespace: photo(scene.slice(0, 20) + "\n" + scene.slice(20)),
    prefix: photo("data:image/png;base64," + scene),
    noPadding: photo(paddedPNG(65536).replace(/=+$/, "")),
    animated: photo(animatedPNG()),
    webp: photo(webp, "png"),
    gif: photo(gif2),
    damaged: photo(scene.slice(0, -24)),
    data: photo("$not-base64"),
    empty: photo(""),
    format: photo(scene, "PNG"),
    missing: { data_base64: scene },
    part: { part: "missing" },
    type: { ...photo(scene), type: "audio" },
  }))
    // Sources checked 2026-12-18 · dec.jev.errors
    // https://api.typesafe.ai/openapi.json
    yield sample(
      "image/error-" + id,
      invalid,
      withFile(asset),
      bad("Invalid image data or asset format."),
      enabled,
    );
  yield* mediaImagePartial();
}

function* mediaModels(): Plan {
  const box = withFile(photo(scene), place, { region: locate });
  for (const model of [
    "jev-1.13.0",
    "jev-1.14.0",
    "jev-1.16.0",
    jev,
    "jev-preview",
  ]) {
    const resolved =
      model === jev
        ? "jev-1.14.0"
        : model === "jev-preview"
          ? "jev-1.16.0"
          : model;
    const capabilities = versions + " dec.jev.aliases ";
    // Sources checked 2026-12-18 · dec.jev.versions dec.jev.aliases dec.jev.assets
    // https://docs.typesafe.ai/images
    // https://docs.typesafe.ai/models
    // https://api.typesafe.ai/openapi.json
    yield sample(
      "models/" + model,
      capabilities + images,
      { ...withFile(photo(scene)), model },
      result(answer, jevUsage(381), resolved),
      enabled,
    );
    // Sources checked 2026-12-18 · dec.jev.versions dec.jev.aliases dec.jev.box
    // https://docs.typesafe.ai/images
    // https://docs.typesafe.ai/models
    // https://docs.typesafe.ai/primitives/box
    yield sample(
      "box/" + model,
      capabilities + boxes,
      { ...box, model },
      model === "jev-1.13.0"
        ? bad("This model cannot answer box questions.")
        : result(
            { region: { ...location, confidence: model === jev ? 0 : 0.934 } },
            jevUsage(397, 5),
            resolved,
          ),
      enabled,
    );
  }
  // Sources checked 2026-12-18 · dec.jev.box
  // https://docs.typesafe.ai/primitives/box
  yield sample(
    "box/no-picture",
    boxes,
    make(evidence, { region: locate }),
    bad("Box requires an image."),
    enabled,
  );
  // Sources checked 2026-12-18 · dec.jev.box
  // https://docs.typesafe.ai/primitives/box
  yield sample(
    "box/absent-object",
    boxes,
    withFile(photo(scene), place, {
      absent: { type: "noul", instructions: "Is there a ship?" },
      ship: { type: "box", instructions: "Find the ship." },
      panel: locate,
    }),
    result({
      absent: { type: "noul", noul: 0 },
      ship: { ...location, confidence: 0.01 },
      panel: location,
    }),
    enabled,
  );
  // Sources checked 2026-12-18 · dec.jev.errors dec.jev.box
  // https://api.typesafe.ai/openapi.json
  // https://docs.typesafe.ai/primitives/box
  yield sample(
    "box/disabled",
    invalid + " " + boxes,
    box,
    bad("Enable images and box questions."),
    {
      absentHeaders: Object.keys(vision),
    },
  );
  // Sources checked 2026-12-18 · dec.jev.errors
  // https://api.typesafe.ai/openapi.json
  yield sample(
    "image/disabled",
    invalid,
    withFile(photo(scene)),
    bad("Enable images first."),
    {
      headers: long,
      absentHeaders: Object.keys(vision),
    },
  );
}

function* mediaImagePartial(): Plan {
  // Sources checked 2026-12-18 · dec.jev.errors
  // https://api.typesafe.ai/openapi.json
  yield sample(
    "image/partial",
    invalid,
    make([place, badge], questions, {
      assets: {
        [place]: photo(scene),
        [badge]: photo("not-an-image"),
      },
    }),
    bad("Invalid second asset."),
    enabled,
  );
  for (const [id, state] of Object.entries({
    unreferenced: evidence,
    keyOnly: { [place]: "panel" },
  }))
    // Sources checked 2026-12-18 · dec.jev.references dec.jev.errors
    // https://docs.typesafe.ai/images
    // https://api.typesafe.ai/openapi.json
    yield sample(
      "image/" + id,
      references + " " + invalid,
      withFile(photo(scene), state),
      bad("Unused image reference."),
      enabled,
    );
  for (const [id, ref, status] of [
    ["space", "\n \t", 400],
    ["empty", "", 400],
    ["utf8", "猫".repeat(341) + "a", 200],
    ["over", "猫".repeat(341) + "aa", 413],
  ] as const)
    // Sources checked 2026-12-18 · dec.jev.references
    // https://docs.typesafe.ai/images
    yield sample(
      "reference/" + id,
      references,
      make([ref], questions, { assets: { [ref]: photo(scene) } }),
      status === 200 ? result() : bad("Invalid asset reference.", status),
      enabled,
    );
  for (const excess of [false, true]) {
    const refs = Array.from({ length: 64 }, (_, i) =>
      ("ref" + i + ".").padEnd(1024, "a"),
    );
    if (excess) refs.push("z");
    // Sources checked 2026-12-18 · dec.jev.references
    // https://docs.typesafe.ai/images
    yield sample(
      "reference/total-" + (excess ? "over" : "exact"),
      references,
      make(refs, questions, {
        assets: Object.fromEntries(
          refs.map((key, i) => [key, photo(png(i, 280))]),
        ),
      }),
      excess
        ? tooBig("Combined reference length")
        : result(answer, jevUsage(12900)),
      { headers: { ...vision, ...long } },
    );
  }
  // Sources checked 2026-12-18 · dec.jev.references
  // https://docs.typesafe.ai/images
  yield sample(
    "reference/expanded",
    references,
    withFile(photo(png(7, 1568)), Array(24000).fill(place)),
    tooBig("Expanded request"),
    enabled,
    "The origin reports post-processing limits. The client uploads one image.",
  );
  const names = Array.from({ length: 24 }, (_, i) => "key-" + i + ".");
  // Sources checked 2026-12-18 · dec.jev.references
  // https://docs.typesafe.ai/images
  yield sample(
    "reference/processed",
    references,
    make(names, questions, {
      assets: Object.fromEntries(
        names.map((key, i) => [key, photo(png(i + 3, 1568))]),
      ),
    }),
    tooBig("Processed image collection"),
    enabled,
    "The mock chooses a server-side re-encoding with a combined size above 32 MiB.",
  );
}

const meta = (value: Obj) => ({
  ...fieldPart("request", JSON.stringify(value)),
  mime: "application/json",
});
const document = meta(withFile({ part: "file-A" }));
const binary = filePart("file-A", "panel.png", "image/png", scene);
const extra = filePart("file-B", "other.jpg", "image/jpeg", jpeg);
const send = (
  id: string,
  multipart: Upload[],
  reply: Reply,
  tags = files,
  encoding?: Request["encoding"],
) =>
  sample("multipart/" + id, tags, undefined, reply, {
    ...enabled,
    multipart,
    encoding,
  });
const multiple = make([badge, place, place], questions, {
  assets: {
    [place]: {
      type: "image",
      part: "file-A",
      format: "png",
      data_base64: png(6, 400),
    },
    [badge]: { part: "file-B" },
  },
});
function* multipart(): Plan {
  for (const [key, upload] of Object.entries({
    png: binary,
    jpeg: filePart("file-A", "north.jpg", "image/jpeg", jpeg),
    jpg: filePart("file-A", "north.jpg", "image/jpg", jpeg),
    octet: { ...binary, mime: "application/octet-stream" },
    unspecified: {
      name: "file-A",
      filename: "north.png",
      value: scene,
      binary: true as const,
    },
  }))
    // Sources checked 2026-12-18 · dec.jev.multipart
    // https://api.typesafe.ai/openapi.json
    yield send(key, [document, upload], result());

  // Sources checked 2026-12-18 · dec.jev.multipart dec.jev.references
  // https://api.typesafe.ai/openapi.json
  // https://docs.typesafe.ai/images
  yield send(
    "prefer-part",
    [meta(multiple), extra, binary],
    result(),
    files + " " + references,
  );
  for (const method of ["gzip", "x-gzip", "zstd"] as const)
    // Sources checked 2026-12-18 · dec.jev.multipart dec.jev.compression
    // https://api.typesafe.ai/openapi.json
    // https://docs.typesafe.ai/api/errors
    yield send(
      "compressed-" + method,
      [meta(multiple), binary, extra],
      result(),
      files + " " + compression,
      method,
    );
  // Sources checked 2026-12-18 · dec.jev.multipart
  // https://api.typesafe.ai/openapi.json
  yield send(
    "animated",
    [document, { ...binary, value: animatedPNG() }],
    bad("Animated PNG rejected."),
  );
  // Sources checked 2026-12-18 · dec.jev.multipart
  // https://api.typesafe.ai/openapi.json
  yield send(
    "unused-base64",
    [meta(withFile({ ...photo("!"), part: "file-A" })), binary],
    result(),
  );
  // Sources checked 2026-12-18 · dec.jev.multipart
  // https://api.typesafe.ai/openapi.json
  yield send(
    "missing-preferred",
    [meta(withFile({ ...photo(scene), part: "file-A" }))],
    bad("The named file part is missing."),
  );
  // Sources checked 2026-12-18 · dec.jev.multipart
  // https://api.typesafe.ai/openapi.json
  yield send(
    "inline-and-file",
    [
      meta(
        make([place, badge], questions, {
          assets: { [place]: { part: "file-A" }, [badge]: photo(jpeg, "jpg") },
        }),
      ),
      binary,
    ],
    result(),
  );
  yield* invalidMultipart();
}
function* invalidMultipart(): Plan {
  for (const [id, parts] of Object.entries({
    order: [binary, document],
    missing: [document],
    duplicate: [document, binary, binary],
    duplicateJSON: [document, document, binary],
    unused: [document, extra, binary],
    wrongName: [{ ...document, name: "metadata" }, binary],
    wrongJSON: [{ ...document, mime: "text/plain" }, binary],
    wrongMime: [document, { ...binary, mime: "image/webp" }],
    empty: [document, { ...binary, name: "" }],
    reserved: [document, { ...binary, name: "request" }],
    twoOwners: [
      meta(
        make([place, badge], questions, {
          assets: { [place]: { part: "file-A" }, [badge]: { part: "file-A" } },
        }),
      ),
      binary,
    ],
  }))
    // Sources checked 2026-12-18 · dec.jev.multipart dec.jev.errors
    // https://api.typesafe.ai/openapi.json
    yield send(
      "error-" + id,
      parts,
      bad("Invalid multipart image binding."),
      files + " " + invalid,
    );
  for (const size of [16 * amount, 16 * amount + 1]) {
    const value = paddedPNG(size);
    const reply = size === 16 * amount ? result() : tooBig("Image file");
    // Sources checked 2026-12-18 · dec.jev.multipart dec.jev.imageLimits
    // https://api.typesafe.ai/openapi.json
    // https://docs.typesafe.ai/images
    yield send(
      "file-size-" + size,
      [document, { ...binary, value }],
      reply,
      files + " " + limits,
    );
    // Sources checked 2026-12-18 · dec.jev.imageLimits
    // https://docs.typesafe.ai/images
    yield sample(
      "image/file-size-" + size,
      limits,
      withFile(photo(value)),
      reply,
      enabled,
    );
  }
  // Sources checked 2026-12-18 · dec.jev.imageLimits dec.jev.multipart
  // https://docs.typesafe.ai/images
  // https://api.typesafe.ai/openapi.json
  yield send(
    "body-framing",
    [
      meta(multiple),
      { ...binary, value: paddedPNG(16 * amount) },
      filePart(
        "file-B",
        "second.png",
        "image/png",
        paddedPNG(16 * amount - Buffer.byteLength(meta(multiple).value) - 1, 2),
      ),
    ],
    tooBig("Multipart body"),
    limits + " " + files,
  );
}

function nest(depth: number) {
  let value: unknown = "Receipt";
  for (let i = 0; i < depth; i++) value = i % 2 ? { nested: value } : [value];
  return value;
}

// RFC 8878, one final raw block with no content size. Only the declared window changes.
function zstdWindow(document: string, descriptor: number) {
  const payload = Buffer.from(document);
  const header = Buffer.from([0x28, 0xb5, 0x2f, 0xfd, 0, descriptor, 0, 0, 0]);
  header.writeUIntLE(payload.length * 8 + 1, 6, 3);
  return Buffer.concat([header, payload]).toString("base64");
}

/** The gateway routes by the body, so it answers itself when it cannot read one. */
const unread = (spec: Specimen) =>
  unimplemented(
    spec,
    openaiError("json", matches(".+"), null, "invalid_json"),
    "The gateway needs the model before it can pick a provider, and decodes no compressed requests.",
  );

function* transport(): Plan {
  const body = make(item);
  const tags = encoding + " " + compression;
  const data = JSON.stringify(body);
  for (const method of ["gzip", "x-gzip", "zstd"] as const)
    // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
    // https://docs.typesafe.ai/api/errors
    yield sample("encode/" + method, tags, body, result(), {
      encoding: method,
    });
  const wire = (id: string, bytes: string, reply: Reply, method?: string) =>
    sample("wire/" + id, tags, undefined, reply, {
      bytes,
      headers: {
        "content-type": "application/json",
        ...(method ? { "content-encoding": method } : {}),
      },
    });
  // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
  // https://docs.typesafe.ai/api/errors
  yield wire("window8", zstdWindow(data, 13 << 3), result(), "zstd");
  // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
  // https://docs.typesafe.ai/api/errors
  yield unread(
    wire(
      "window9",
      zstdWindow(data, (13 << 3) + 1),
      bad("Window exceeds 8 MiB."),
      "zstd",
    ),
  );
  for (const method of ["gzip", "x-gzip", "zstd"])
    // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
    // https://docs.typesafe.ai/api/errors
    yield unread(
      wire(
        "damaged-" + method,
        b64("damaged compressed data"),
        bad("Malformed compressed body."),
        method,
      ),
    );
  const twice = gzipSync(gzipSync(data)).toString("base64");
  // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
  // https://docs.typesafe.ai/api/errors
  yield wire(
    "stacked",
    twice,
    bad("Only one encoding is supported.", 415),
    "gzip, gzip",
  );
  // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
  // https://docs.typesafe.ai/api/errors
  yield wire(
    "unsupported",
    b64(data),
    bad("Unsupported Content-Encoding.", 415),
    "identity-new",
  );
  // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
  // https://docs.typesafe.ai/api/errors
  const broken = Buffer.concat([
    Buffer.from('{"state":"'),
    Buffer.from([0xc3, 0x28]),
    Buffer.from(
      '","model":"jev-latest","questions":' + JSON.stringify(questions) + "}",
    ),
  ]).toString("base64");
  yield unread(wire("utf8", broken, bad("Invalid UTF-8.")));
  // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
  // https://docs.typesafe.ai/api/errors
  yield unread(
    wire("bom", b64("\uFEFF" + data), bad("A UTF-8 BOM is not allowed.")),
  );
  for (const number of ["NaN", "Infinity", "-Infinity", "1e400"]) {
    // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
    // https://docs.typesafe.ai/api/errors
    const spec = wire(
      "number-" + number,
      b64(JSON.stringify(make({ n: "TOKEN" })).replace('"TOKEN"', number)),
      bad("Expected a finite number."),
    );
    // Only the last one is JSON.
    yield number === "1e400" ? spec : unread(spec);
  }
  for (const n of [64, 65]) {
    for (const [key, value] of Object.entries({
      state: make(nest(n)),
      instructions: make(evidence, {
        duplicate: { type: "noul", instructions: nest(n) },
      }),
      criteria: make(evidence, {
        duplicate: { ...question, criteria: { true: nest(n - 1) } },
      }),
    }))
      // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
      // https://docs.typesafe.ai/api/errors
      yield sample(
        "depth/" + key + "-" + n,
        tags,
        value,
        n === 64 ? result() : bad("Too many nested containers."),
      );
  }
  yield* transportLength(tags, data, wire);
}

function* transportLength(
  tags: string,
  data: string,
  wire: (id: string, bytes: string, reply: Reply, method?: string) => Specimen,
): Plan {
  const bounded = (size: number) =>
    data + " ".repeat(size - Buffer.byteLength(data));
  for (const size of [32 * amount, 32 * amount + 1]) {
    const raw = bounded(size);
    const reply = size === 32 * amount ? result() : tooBig("Request body");
    // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
    // https://docs.typesafe.ai/api/errors
    yield sample(
      "length/" + size,
      tags,
      undefined,
      reply,
      { raw },
      "Trailing JSON whitespace counts toward the wire length.",
    );
    // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
    // https://docs.typesafe.ai/api/errors
    yield sample("length/gzip-" + size, tags, undefined, reply, {
      raw,
      encoding: "gzip",
    });
  }
  // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.compression
  // https://docs.typesafe.ai/api/errors
  yield wire(
    "compressed-too-large",
    gzipSync(bounded(32 * amount - 1), { level: 0 }).toString("base64"),
    tooBig("Encoded body"),
    "gzip",
  );
  const budget = "dec.jev.context";
  const over = bad({
    code: "max_tokens_exceeded",
    message: "Context limit exceeded.",
  });
  for (const [label, count, n, tokens] of [
    ["one", 1, 40000, 40025],
    ["batch", 3, 24000, 72031],
    ["huge", 1, 270000, 270025],
  ] as const) {
    const items = Array.from({ length: count }, (_, i) => [
      "q" + i,
      { type: "noul", instructions: "north ".repeat(n) + "Open?" },
    ]);
    const body = make("Thursday", Object.fromEntries(items));
    // Sources checked 2026-12-18 · dec.jev.context
    // https://docs.typesafe.ai/models
    // https://docs.typesafe.ai/primitives/box
    yield sample("context/" + label, budget, body, over, {
      absentHeaders: Object.keys(long),
    });
    // Sources checked 2026-12-18 · dec.jev.context
    // https://docs.typesafe.ai/models
    // https://docs.typesafe.ai/primitives/box
    yield sample(
      "context/" + label + "-long",
      budget,
      body,
      label === "huge"
        ? over
        : result(
            Object.fromEntries(items.map(([k]) => [k, yes])),
            jevUsage(tokens, count),
          ),
      { headers: long },
      "Token counts represent the mock's context profile.",
    );
  }
  const large = make("The north pier is open. ".repeat(12000));
  // Sources checked 2026-12-18 · dec.jev.aliases
  // https://docs.typesafe.ai/models
  yield sample(
    "context/disabled",
    "dec.jev.aliases",
    large,
    bad({ code: "max_tokens_exceeded", message: "Context limit exceeded." }),
    { absentHeaders: Object.keys(long) },
  );
  // Sources checked 2026-12-18 · dec.jev.aliases
  // https://docs.typesafe.ai/models
  yield sample(
    "context/enabled",
    "dec.jev.aliases",
    large,
    result(answer, jevUsage(72013)),
    { headers: long },
  );
}

function* rejected(): Plan {
  for (const [id, q, reply] of [
    [
      "no-description",
      make(item, {
        duplicate: { type: "noul", instructions: null, criteria: null },
      }),
      validation(
        ["questions", "duplicate", "noul"],
        "value_error",
        "Specify instructions or describe an outcome.",
      ),
    ],
    [
      "missing",
      { model: jev, state: item },
      validation(["questions"], "missing", "Field required"),
    ],
    [
      "wrong",
      make(item, { duplicate: { type: "predicate" } }),
      validation(
        ["questions", "duplicate"],
        "union_tag_invalid",
        "Unknown question type.",
        {
          input: '{"type":"predicate"}',
          ctx: { discriminator: "type" },
        },
      ),
    ],
    [
      "no-questions",
      make(item, {}),
      validation(["questions"], "too_short", "Ask at least one question."),
    ],
    [
      "empty-criteria",
      make(item, { urgency: { type: "score" } }),
      validation(
        ["questions", "urgency", "score", "criteria"],
        "missing",
        "Field required",
        {
          input: '{"type":"score"}',
        },
      ),
    ],
    [
      "array",
      make(item, { urgency: { type: "score", criteria: ["ok", null] } }),
      validation(
        ["questions", "urgency", "score", "criteria", 1],
        "string_type",
        "Use a description.",
        {
          input: "null",
        },
      ),
    ],
    [
      "multiple",
      make(55, { level: { type: "choice" } }),
      bad(
        [
          {
            loc: ["body", "state"],
            msg: "Unsupported state.",
            type: "value_error",
          },
          {
            loc: ["body", "questions", "level", "choice", "criteria"],
            msg: "Field required",
            type: "missing",
          },
        ],
        422,
      ),
    ],
  ] as const)
    // Sources checked 2026-12-18 · dec.jev.errors
    // https://api.typesafe.ai/openapi.json
    yield sample("reject/" + id, invalid, q, reply);
  for (const [status, detail] of [
    [401, "Invalid key."],
    [429, "Rate limited."],
    [529, "Overloaded."],
  ] as const)
    // Sources checked 2026-12-18 · dec.jev.encoding dec.jev.errors
    // https://docs.typesafe.ai/api/errors
    // https://api.typesafe.ai/openapi.json
    yield sample(
      "status/" + status,
      encoding + " " + invalid,
      make(),
      json({ detail }, status, status === 401 ? {} : { "retry-after": "3" }),
    );
}

export function* jevDecisions(): Plan {
  // Sources checked 2026-12-18 · dec.jev.catalog
  // https://api.typesafe.ai/openapi.json
  yield single(
    "decision/jev/models",
    "dec.jev.catalog",
    route("system_one", jev),
    same(
      request("/v1/models", undefined, { method: "GET" }),
      json({
        models: [
          {
            name: "jev-preview",
            description: "Preview decision model.",
            release_date: "2026-12-16",
          },
          {
            name: jev,
            description: "Stable decision model.",
            release_date: "2026-10-14",
          },
        ],
      }),
    ),
  );
  yield* decisions();
  yield* media();
  yield* multipart();
  yield* transport();
  yield* rejected();
}
