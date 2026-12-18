import {
  type Target,
  comment,
  data,
  json,
  live,
  request,
  stream,
  type Headers,
  type Obj,
} from "../contract";
import { dialogue, route, same, single, type Plan } from "../examples";
import { hosted, instruction, prompt, reference } from "./common";

const create = "img.replicate.create";
const state = "img.replicate.state";
const formats = "img.replicate.flux";
const google = "img.replicate.google";
const openai = "img.replicate.openai";
export const flux = "black-forest-labs/flux-1.1-pro";
export const kontext = "black-forest-labs/flux-kontext-pro";
export const flux2 = "black-forest-labs/flux-2-pro";
export const pro = "google/nano-banana-pro";
export const banana = "google/nano-banana-3";
export const gpt = "openai/gpt-image-2";
const pinned = "0123456789abcdef".repeat(4);
const model = "demo-lab/harbor";
const id = "cky59275mdrm80cpw83rcn0000";
const item = "/v1/predictions/" + id;
const urls = {
  get: "https://api.replicate.com" + item,
  cancel: "https://api.replicate.com" + item + "/cancel",
  web: "https://replicate.com/p/" + id,
};
const location = { location: urls.get };
const source = { prompt, output_format: "png" };
const first = "https://replicate.delivery.invalid/port/first.png";
const webhook = "https://example.invalid/hooks/finished?test=1&run=2";
const events = ["start", "output", "logs", "completed"];
const get = request(item, undefined, { method: "GET" });
const time = "2026-12-13T10:14:00.000Z";
const start = "2026-12-13T10:14:00.750Z";
const stop = "2026-12-13T10:14:04.500Z";
const plan = (model: string) => route("replicate", model);
export const predictionPath = (model: string) =>
  "/v1/models/" + model + "/predictions";
const file = (format: string, i = 0) =>
  "https://replicate.delivery.invalid/flag/" + i + "." + format;
const control = { input: source, webhook, webhook_events_filter: events };

export function prediction(
  model: string,
  input: Obj,
  status: string,
  output: unknown,
  extra: Obj = {},
) {
  const active = !["starting", "aborted"].includes(status);
  const finished = !["starting", "processing"].includes(status);
  return {
    id,
    model,
    version: "hidden",
    input,
    output,
    status,
    data_removed: false,
    source: "api",
    error: null,
    created_at: time,
    urls,
    ...(active ? { started_at: start, logs: "Preparing.\n" } : { logs: "" }),
    ...(finished
      ? {
          completed_at: stop,
          ...(active
            ? { metrics: { predict_time: 3.75, total_time: 4.5 } }
            : {}),
        }
      : {}),
    ...extra,
  };
}

function* transport(): Plan {
  const version = { version: pinned };
  const deployment = { deployment: "demo-lab/board" };
  for (const [label, path, name, extra, identity] of [
    ["model", predictionPath(flux), flux, {}, {}],
    ["version", "/v1/predictions", model, version, version],
    [
      "qualified",
      "/v1/predictions",
      model,
      { version: model + ":" + pinned },
      version,
    ],
    ["official", "/v1/predictions", flux, { version: flux }, {}],
    [
      "deployment",
      "/v1/deployments/demo-lab/board/predictions",
      model,
      {},
      { ...version, ...deployment },
    ],
  ] as [string, string, string, Obj, Obj][]) {
    const origin = plan(name);
    const post = (headers: Headers = {}) =>
      request(path, { ...control, ...extra }, { headers });
    const record = (status: string, output: unknown, extra: Obj = {}) =>
      prediction(name, source, status, output, { ...identity, ...extra });
    const off = record("starting", null);
    const active = record("processing", null);
    const done = record("succeeded", first);
    for (const prefer of ["wait", "wait=5", "wait=60"]) {
      // Sources checked 2026-12-18 · img.replicate.create
      // https://replicate.com/docs/topics/predictions/create-a-prediction
      // https://api.replicate.com/openapi.json
      yield single(
        "image/replicate/" + label + "-" + prefer,
        create,
        origin,
        same(post({ prefer }), json(done, 201, location)),
      );
    }
    for (const status of [201, 202]) {
      // Sources checked 2026-12-18 · img.replicate.create img.replicate.state
      // https://replicate.com/docs/topics/predictions/create-a-prediction
      // https://api.replicate.com/openapi.json
      yield dialogue(
        "image/replicate/" + label + "-async-" + status,
        create + " " + state,
        "json",
        origin,
        [
          same(post(), json(off, status, location)),
          same(get, json(active)),
          same(get, json(record("processing", first))),
          same(get, json(done)),
        ],
        "A file can be ready before metrics and completion. Poll with the URL returned by the provider.",
      );
    }
    // Sources checked 2026-12-18 · img.replicate.state
    // https://replicate.com/docs/topics/predictions/create-a-prediction
    yield dialogue(
      "image/replicate/" + label + "-sync-file",
      state,
      "json",
      origin,
      [
        same(
          post({ prefer: "wait" }),
          json(record("processing", first), 201, location),
        ),
        same(get, json(done)),
      ],
    );
    const deadline = "2026-12-13T10:15:30.000Z";
    // Sources checked 2026-12-18 · img.replicate.state
    // https://replicate.com/docs/topics/predictions/create-a-prediction
    yield dialogue(
      "image/replicate/" + label + "-wait-expires",
      state,
      "json",
      origin,
      [
        same(
          post({ prefer: "wait=1", "cancel-after": "1m30s" }),
          json({ ...active, deadline }, 202, location),
        ),
        same(get, json({ ...done, deadline })),
      ],
    );
  }
  yield* transportReplicateRemoved(version);
}

function* transportReplicateRemoved(version: { version: string }): Plan {
  const official = plan(flux);
  yield* transportReplicateDeadline(official);
  // Sources checked 2026-12-18 · img.replicate.state
  // https://replicate.com/docs/topics/predictions/create-a-prediction
  yield single(
    "image/replicate/removed",
    state,
    official,
    same(
      get,
      json(
        prediction(flux, {}, "succeeded", null, {
          data_removed: true,
          logs: "",
          source: "web",
        }),
      ),
    ),
  );
  for (const key of events)
    // Sources checked 2026-12-18 · img.replicate.create
    // https://replicate.com/docs/topics/predictions/create-a-prediction
    // https://api.replicate.com/openapi.json
    yield single(
      "image/replicate/webhook-" + key,
      create,
      official,
      same(
        request(predictionPath(flux), {
          ...control,
          webhook_events_filter: [key],
        }),
        json(prediction(flux, source, "starting", null), 201, location),
      ),
    );
  for (const [name, headers] of Object.entries<Headers>({
    none: { prefer: "wait=0" },
    long: { prefer: "wait=61" },
    short: { "cancel-after": "4s" },
    over: { "cancel-after": "24h1s" },
  }))
    // Sources checked 2026-12-18 · img.replicate.create
    // https://replicate.com/docs/topics/predictions/create-a-prediction
    // https://api.replicate.com/openapi.json
    yield single(
      "image/replicate/bad-" + name,
      create,
      official,
      same(
        request(predictionPath(flux), { input: source }, { headers }),
        json({ detail: "Invalid prediction header." }, 400),
      ),
    );
  for (const [name, body] of Object.entries({
    missingVersion: { input: source },
    missingInput: version,
    badWebhook: {
      ...version,
      input: source,
      webhook: "http://example.invalid",
    },
    filter: { ...version, ...control, webhook_events_filter: ["unrecognized"] },
  }))
    // Sources checked 2026-12-18 · img.replicate.create
    // https://replicate.com/docs/topics/predictions/create-a-prediction
    // https://api.replicate.com/openapi.json
    yield single(
      "image/replicate/invalid-" + name,
      create,
      plan(model),
      same(
        request("/v1/predictions", body),
        json(
          {
            title: "Invalid request",
            detail: "Invalid prediction fields.",
            status: 422,
          },
          422,
        ),
      ),
    );
}

function* transportReplicateDeadline(official: Target): Plan {
  for (const [duration, deadline] of [
    ["5", "2026-12-13T10:14:05Z"],
    ["30s", "2026-12-13T10:14:30Z"],
    ["5m", "2026-12-13T10:19:00Z"],
    ["2h", "2026-12-13T12:14:00Z"],
    ["1h2m3s", "2026-12-13T11:16:03Z"],
    ["24h", "2026-12-14T10:14:00Z"],
  ]) {
    const headers = { "cancel-after": duration, prefer: "wait=1" };
    const posted = request(predictionPath(flux), control, { headers });
    // Sources checked 2026-12-18 · img.replicate.state
    // https://replicate.com/docs/topics/predictions/create-a-prediction
    yield dialogue(
      "image/replicate/deadline-" + duration,
      state,
      "json",
      official,
      [
        same(
          posted,
          json(
            prediction(flux, source, "processing", null, { deadline }),
            202,
            location,
          ),
        ),
        same(
          get,
          json(prediction(flux, source, "succeeded", first, { deadline })),
        ),
      ],
    );
  }
  for (const status of ["aborted", "canceled"]) {
    const deadline = "2026-12-13T10:14:05Z";
    const now = status === "aborted" ? "starting" : "processing";
    const final = prediction(flux, source, status, null, {
      deadline,
      completed_at: deadline,
      ...(status === "canceled"
        ? { metrics: { total_time: 5, predict_time: 4.25 } }
        : {}),
    });
    // Sources checked 2026-12-18 · img.replicate.state
    // https://replicate.com/docs/topics/predictions/create-a-prediction
    yield dialogue(
      "image/replicate/expired-" + status,
      state,
      "json",
      official,
      [
        same(
          request(predictionPath(flux), control, {
            headers: { "cancel-after": "5s" },
          }),
          json(
            prediction(flux, source, now, null, { deadline }),
            201,
            location,
          ),
        ),
        same(get, json(final)),
      ],
    );
  }
  // Sources checked 2026-12-18 · img.replicate.state
  // https://replicate.com/docs/topics/predictions/create-a-prediction
  yield dialogue("image/replicate/cancel", state, "json", official, [
    same(
      request(predictionPath(flux), control),
      json(prediction(flux, source, "processing", null), 201, location),
    ),
    same(
      request(item + "/cancel"),
      json(prediction(flux, source, "canceled", null)),
    ),
  ]);
  // Sources checked 2026-12-18 · img.replicate.state
  // https://replicate.com/docs/topics/predictions/create-a-prediction
  yield dialogue("image/replicate/failure", state, "json", official, [
    same(
      request(predictionPath(flux), { input: source }),
      json(prediction(flux, source, "starting", null), 201, location),
    ),
    same(
      get,
      json(
        prediction(flux, source, "failed", null, {
          error: "Renderer unavailable.",
          logs: "Worker failed.\n",
        }),
      ),
    ),
  ]);
}

export const runPrediction = (model: string, input: Obj) =>
  request(predictionPath(model), { input }, { headers: { prefer: "wait" } });
const post = (
  name: string,
  cap: string,
  model: string,
  input: Obj,
  output: unknown,
  note?: string,
) =>
  single(
    "image/replicate/" + name,
    cap,
    plan(model),
    same(
      runPrediction(model, input),
      json(prediction(model, input, "succeeded", output), 201, location),
    ),
    note,
  );
const bad = (
  name: string,
  cap: string,
  model: string,
  input: Obj,
  key: string,
) =>
  single(
    "image/replicate/reject-" + name,
    cap,
    plan(model),
    same(
      runPrediction(model, input),
      json(
        {
          title: "Invalid input",
          detail: "Invalid input." + key,
          status: 422,
          invalid_fields: [
            {
              type: "invalid",
              field: "input." + key,
              description: "Outside the provider schema.",
            },
          ],
        },
        422,
      ),
    ),
  );
const refs = (n: number) =>
  Array.from({ length: n }, (_, i) =>
    i === 0
      ? hosted
      : i === 1
        ? reference.image_url
        : "https://example.invalid/asset-" + i + ".png",
  );

function* fluxModels(): Plan {
  for (const [model, min, max, step] of [
    [flux, 256, 1440, 32],
    [flux2, 256, 2048, 16],
  ] as const) {
    const current = model === flux2;
    for (const [label, width, height] of [
      ["minimum", min, min],
      ["maximum", max, max],
      ["steps", min + step, min + 2 * step],
      ["rounded", 1001, 1141],
    ] as const) {
      // Sources checked 2026-12-18 · img.replicate.flux
      // https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema
      // https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema
      // https://replicate.com/black-forest-labs/flux-2-pro/api/schema
      yield post(
        model + "-" + label,
        formats,
        model,
        {
          prompt,
          aspect_ratio: "custom",
          seed: 0,
          width,
          height,
          output_format: "png",
          output_quality: 100,
          safety_tolerance: 2,
        },
        first,
        "Keep submitted dimensions exact. The upstream model can round its own render size.",
      );
    }
    for (const output_format of ["jpg", "webp", "png"])
      for (const quality of [0, 100]) {
        const input = current
          ? {
              input_images: refs(8),
              resolution: "match_input_image",
              aspect_ratio: "match_input_image",
            }
          : {
              image_prompt: reference.image_url,
              prompt_upsampling: false,
              aspect_ratio: "1:1",
            };
        // Sources checked 2026-12-18 · img.replicate.flux
        // https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema
        // https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema
        // https://replicate.com/black-forest-labs/flux-2-pro/api/schema
        yield post(
          model + "-" + output_format + "-" + quality,
          formats,
          model,
          {
            prompt,
            ...input,
            seed: 312,
            output_format,
            output_quality: quality,
            safety_tolerance: quality ? 2 : 1,
          },
          file(output_format),
        );
      }
    // Sources checked 2026-12-18 · img.replicate.flux
    // https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema
    // https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema
    // https://replicate.com/black-forest-labs/flux-2-pro/api/schema
    yield post(
      model + "-ceiling",
      formats,
      model,
      { ...source, safety_tolerance: current ? 5 : 6 },
      first,
    );
    for (const [key, values] of Object.entries({
      width: [min - 1, max + 1],
      height: [min - 1, max + 1],
      output_quality: [-1, 101],
      safety_tolerance: [0, current ? 6 : 7],
    }))
      for (const value of values)
        // Sources checked 2026-12-18 · img.replicate.flux
        // https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema
        // https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema
        // https://replicate.com/black-forest-labs/flux-2-pro/api/schema
        yield bad(
          model + "-" + key + "-" + value,
          formats,
          model,
          {
            ...source,
            aspect_ratio: "custom",
            width: 512,
            height: 512,
            [key]: value,
          },
          key,
        );
  }
  yield* fluxModelsFlux2Resolution();
}

function* fluxModelsFlux2Resolution(): Plan {
  for (const resolution of ["0.5 MP", "1 MP", "2 MP", "4 MP"]) {
    // Sources checked 2026-12-18 · img.replicate.flux
    // https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema
    // https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema
    // https://replicate.com/black-forest-labs/flux-2-pro/api/schema
    yield post(
      "flux2-resolution-" + resolution.replace(" ", "-"),
      formats,
      flux2,
      {
        ...source,
        resolution,
        input_images: [],
        aspect_ratio: "4:3",
      },
      first,
    );
  }
  // Sources checked 2026-12-18 · img.replicate.flux
  // https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema
  // https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema
  // https://replicate.com/black-forest-labs/flux-2-pro/api/schema
  yield bad(
    "flux2-nine",
    formats,
    flux2,
    { ...source, input_images: refs(9) },
    "input_images",
  );
  for (const tolerance of [0, 2])
    for (const format of ["jpg", "png"])
      // Sources checked 2026-12-18 · img.replicate.flux
      // https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema
      // https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema
      // https://replicate.com/black-forest-labs/flux-2-pro/api/schema
      yield post(
        "kontext-" + tolerance + "-" + format,
        formats,
        kontext,
        {
          prompt: instruction,
          seed: null,
          input_image: hosted,
          aspect_ratio: "match_input_image",
          safety_tolerance: tolerance,
          output_format: format,
          prompt_upsampling: !!tolerance,
        },
        file(format),
      );
  // Sources checked 2026-12-18 · img.replicate.flux
  // https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema
  // https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema
  // https://replicate.com/black-forest-labs/flux-2-pro/api/schema
  yield bad(
    "kontext-tolerance",
    formats,
    kontext,
    { ...source, input_image: hosted, safety_tolerance: 3 },
    "safety_tolerance",
  );
  // Sources checked 2026-12-18 · img.replicate.flux
  // https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema
  // https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema
  // https://replicate.com/black-forest-labs/flux-2-pro/api/schema
  yield bad(
    "kontext-mime",
    formats,
    kontext,
    { ...source, output_format: "jpeg" },
    "output_format",
  );
}

function* providers(): Plan {
  for (const resolution of ["1K", "2K", "4K"])
    for (const safety_filter_level of [
      "block_low_and_above",
      "block_medium_and_above",
      "block_only_high",
    ]) {
      // Sources checked 2026-12-18 · img.replicate.google
      // https://replicate.com/google/nano-banana-pro/api/schema
      // https://replicate.com/google/nano-banana-3/api/schema
      yield post(
        "banana-pro-" + resolution + "-" + safety_filter_level,
        google,
        pro,
        {
          ...source,
          resolution,
          image_input: refs(14),
          aspect_ratio: "match_input_image",
          safety_filter_level,
          allow_fallback_model: resolution === "1K",
        },
        first,
        "The provider ignores the deprecated fallback control. The submitted field remains observable.",
      );
    }
  // Sources checked 2026-12-18 · img.replicate.google
  // https://replicate.com/google/nano-banana-pro/api/schema
  // https://replicate.com/google/nano-banana-3/api/schema
  yield bad(
    "banana-pro-fifteen",
    google,
    pro,
    { ...source, image_input: refs(15) },
    "image_input",
  );
  for (const resolution of ["1K", "2K", "4K", "8K"])
    for (const thinking_level of ["minimal", "medium", "high"]) {
      for (const transparent_background of [true, false]) {
        const q = {
          prompt,
          output_format: "jpg",
          resolution,
          thinking_level,
          transparent_background,
          image_input: transparent_background ? [hosted] : [],
          aspect_ratio: transparent_background ? "match_input_image" : "3:2",
        };
        // Sources checked 2026-12-18 · img.replicate.google
        // https://replicate.com/google/nano-banana-pro/api/schema
        // https://replicate.com/google/nano-banana-3/api/schema
        yield post(
          "banana3-" +
            resolution +
            "-" +
            thinking_level +
            "-" +
            transparent_background,
          google,
          banana,
          q,
          transparent_background ? first : file("jpg"),
        );
      }
    }
  // Sources checked 2026-12-18 · img.replicate.google
  // https://replicate.com/google/nano-banana-pro/api/schema
  // https://replicate.com/google/nano-banana-3/api/schema
  yield bad(
    "banana3-thinking",
    google,
    banana,
    { ...source, thinking_level: "low" },
    "thinking_level",
  );
  yield* providersGpt();
}

function* providersGpt(): Plan {
  for (const quality of ["auto", "low", "medium", "high"])
    for (const output_format of ["jpeg", "webp", "png"]) {
      const input = {
        prompt,
        output_format,
        quality,
        background: "opaque",
        moderation: "low",
        aspect_ratio: "3:2",
        input_images: refs(3),
        number_of_images: 2,
        ...(output_format !== "png"
          ? { output_compression: output_format === "jpeg" ? 0 : 100 }
          : {}),
      };
      // Sources checked 2026-12-18 · img.replicate.openai
      // https://replicate.com/openai/gpt-image-2/api/schema
      yield post("gpt-" + quality + "-" + output_format, openai, gpt, input, [
        file(output_format),
        file(output_format, 1),
      ]);
    }
  for (const aspect_ratio of [
    "1:1",
    "2:3",
    "4:3",
    "3:4",
    "16:9",
    "9:16",
    "auto",
    "1024x1024",
    "1536x1024",
    "1024x1536",
    "1536x1152",
    "1152x1536",
    "2048x2048",
    "2048x1152",
    "1152x2048",
    "3840x2160",
    "2160x3840",
  ])
    // Sources checked 2026-12-18 · img.replicate.openai
    // https://replicate.com/openai/gpt-image-2/api/schema
    yield post(
      "gpt-aspect-" + aspect_ratio.replace(":", "-"),
      openai,
      gpt,
      {
        ...source,
        aspect_ratio,
        background: "auto",
        moderation: "auto",
        input_images: null,
        number_of_images: 1,
      },
      [first],
    );
  // Sources checked 2026-12-18 · img.replicate.openai
  // https://replicate.com/openai/gpt-image-2/api/schema
  yield post(
    "gpt-ten",
    openai,
    gpt,
    { ...source, number_of_images: 10 },
    Array.from({ length: 10 }, (_, n) => file("png", n)),
  );
  for (const [key, values] of Object.entries({
    number_of_images: [0, 11],
    output_compression: [-1, 101],
    background: ["transparent"],
    output_format: ["jpg"],
  }))
    for (const value of values)
      // Sources checked 2026-12-18 · img.replicate.openai
      // https://replicate.com/openai/gpt-image-2/api/schema
      yield bad(
        "gpt-" + key + "-" + value,
        openai,
        gpt,
        { ...source, [key]: value },
        key,
      );
}

function* streamLink(): Plan {
  const model = "meta/meta-llama-3-70b-instruct";
  const path = "/stream.replicate.com/v1/files/bcwr-synthetic-42";
  const input = { prompt: "Name the next boarding area." };
  const initial = prediction(model, input, "starting", null, {
    urls: { ...urls, stream: "{{origin}}" + path },
  });
  const post = same(
    request(predictionPath(model), { input, stream: true }),
    json(initial, 201, location),
  );
  const read = request(path, undefined, {
    method: "GET",
    headers: { accept: "text/event-stream" },
  });
  for (const reason of ["ok", "canceled", "error"]) {
    const parts = [
      data("North", "output", "1798000100:0"),
      data(" pier.", "output", "1798000100:1"),
    ];
    const events = [
      comment("408: 408 Request Timeout"),
      ...parts,
      ...(reason === "error"
        ? [data({ detail: "Render unavailable." }, "error")]
        : []),
      data(reason === "ok" ? {} : { reason }, "done"),
    ];
    // Sources checked 2026-12-18 · img.replicate.events
    // https://replicate.com/docs/topics/predictions/streaming
    yield dialogue(
      "image/replicate/stream-" + reason,
      "img.replicate.events",
      "sse",
      plan(model),
      [
        post,
        same(
          read,
          stream("sse", events, { fragment: true }),
          live("North", "pier"),
        ),
      ],
      "A local prefix stands in for stream.replicate.com. This verifies the advertised path and SSE, not external host routing.",
    );
  }
}

export function* replicate(): Plan {
  yield* transport();
  yield* fluxModels();
  yield* providers();
  yield* streamLink();
}
