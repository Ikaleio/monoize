import {
  both,
  comment,
  data,
  done,
  json,
  live,
  request,
  signal,
  stream,
  type Headers,
  type Mode,
  type Obj,
  type Reply,
} from "../contract";
import {
  dialogue,
  route,
  same,
  single,
  variants,
  type Plan,
} from "../examples";
import { b64, jpeg, paddedPNG, png, pngURI, webp } from "../fixtures/media";
import {
  created,
  gif,
  heldMedia,
  hosted,
  instruction,
  markup,
  prompt,
  reference,
  square,
  sun,
} from "./common";

const create = "img.router.request";
const edit = "img.router.edit";
const events = "img.router.stream";
const jobs = "img.router.job";
const layers = "img.router.layers";
const api = "/api/v1/images";
const seed = "bytedance-seed/seedream-4.5";
const openai = "openai/" + sun;
const flux = "black-forest-labs/flux.2-pro";
const animation = "openai/gpt-image-2.6-flare";
const id = "gen-img-1798000100-SyntheticPort4200123";
const address =
  "https://media.example.invalid/flag.png?sig=fictional&exp=1798086500";
const source = "https://example.invalid/board.png";
const expires_at = created + 86400;
const heads = { "x-generation-id": id, "x-provider-name": "OpenAI" };
export const charges = {
  prompt_tokens: 16,
  completion_tokens: 1088,
  total_tokens: 1104,
  prompt_tokens_details: { cached_tokens: 4, cache_write_tokens: 0 },
  completion_tokens_details: { image_tokens: 1056, reasoning_tokens: 32 },
  cost: 0.0235,
  is_byok: false,
  cost_details: {
    upstream_inference_cost: 0.0235,
    upstream_inference_prompt_cost: 0.0001,
    upstream_inference_completions_cost: 0.0234,
    upstream_inference_request_cost: 0,
  },
};
export const routerTarget = (model: string) =>
  route("openrouter_image", model, { base: "/api" });
export const ref = (url: string) => ({ type: "image_url", image_url: { url } });
const ordered = [ref(reference.image_url), ref(hosted), ref(source)];
const modified = { prompt: instruction, input_references: ordered };
const box = {
  absolute: [128, 256, 896, 512],
  normalized: [125, 250, 875, 500],
};
const storage = { provider: { zdr: true, data_collection: "deny" } };
const tracing = {
  trace_id: "18b754bcbad04ba994aeb377cd536a7e",
  trace_name: "harbor",
  span_name: "design",
  parent_span_id: "007dbd4932f849a0",
  generation_name: "blue",
  sequence: [0, false, { port: "北岸" }],
};
const header = (provider: string) => ({
  ...heads,
  "x-provider-name": provider,
});
const style = (model: string, extra: Obj = {}) => ({ model, prompt, ...extra });
const name = (s: string) => "image/router/" + s;
const picture = (
  b64_json: string,
  media_type = "image/png",
  extra: Obj = {},
) => ({
  b64_json,
  media_type,
  ...extra,
});
const generation = (items: Obj[], provider: string, extra: Obj = {}) =>
  json(
    { created, data: items, usage: charges, ...extra },
    200,
    header(provider),
  );
const error = (
  message: string,
  code = 400,
  metadata: Obj = {},
  headers: Headers = {},
) => json({ error: { code, message, metadata } }, code, headers);
const unary = (
  id: string,
  tags: string,
  body: Obj,
  reply: Reply,
  note?: string,
) =>
  single(
    name(id),
    tags,
    routerTarget(String(body.model)),
    same(request(api, body), reply),
    note,
  );

export function preview(b64_json: string, partial_image_index: number) {
  return data({
    type: "image_generation.partial_image",
    b64_json,
    partial_image_index,
  });
}
export function terminal(
  b64_json: string,
  media_type = "image/png",
  usage: Obj = charges,
) {
  return data({
    type: "image_generation.completed",
    b64_json,
    created,
    media_type,
    usage,
  });
}
export function routerRequest(mode: Mode, body: Obj, headers: Headers = {}) {
  return request(api, mode === "sse" ? { ...body, stream: true } : body, {
    headers,
  });
}
export const routerStream = (
  a: string,
  b: string,
  final: string,
  mime = "image/png",
) =>
  stream(
    "sse",
    [
      comment(""),
      preview(a, 0),
      comment(""),
      preview(b, 1),
      terminal(final, mime),
      done,
    ],
    { fragment: true },
    heads,
  );

function* stills(): Plan {
  const packed = generation([picture(png(23))], "OpenAI");
  // Sources checked 2026-12-18 · img.router.request
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield unary("basic", create, style(openai), packed);
  for (const quality of ["auto", "low", "medium", "high", "xhigh", "max"])
    // Sources checked 2026-12-18 · img.router.request
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield unary(
      "quality-" + quality,
      create,
      style(openai, { quality, size: square, output_format: "png" }),
      packed,
    );
  yield* stillsAspect();
  // Sources checked 2026-12-18 · img.router.request
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield unary(
    "transparent",
    create,
    style(openai, { output_format: "png", background: "transparent" }),
    generation([picture(png("layer"))], "OpenAI"),
  );
  // Sources checked 2026-12-18 · img.router.request
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield unary(
    "gif",
    create,
    style(animation, {
      output_format: "gif",
      frame_count: 9,
      frame_duration_ms: 200,
    }),
    generation([picture(gif(9, 20), "image/gif")], "OpenAI"),
  );
  // Sources checked 2026-12-18 · img.router.request
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield unary(
    "fewer",
    create,
    style(openai, { n: 10 }),
    generation([picture(png(2)), picture(png(7))], "OpenAI"),
  );
  // Sources checked 2026-12-18 · img.router.edit
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield unary(
    "references",
    edit,
    style(openai, {
      input_references: Array.from({ length: 16 }, (_, i) =>
        ref(source + "?n=" + i),
      ),
      output_format: "png",
    }),
    packed,
  );
  for (const [key, extra] of Object.entries({
    references: modified,
    markup: { ...modified, markup: ref(markup.image_url) },
    inline: { input_references: [ref(reference.image_url)] },
    public: { input_references: [ref(hosted)] },
  }))
    // Sources checked 2026-12-18 · img.router.edit
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield unary(
      "edit-" + key,
      edit,
      style(openai, extra),
      generation([picture(png("edited"))], "OpenAI"),
    );
  for (const [label, extra] of Object.entries({
    disabled: {},
    retention: storage,
  })) {
    // Sources checked 2026-12-18 · img.router.request
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield unary(
      "url-fallback-" + label,
      create,
      style(openai, { response_format: "url", ...extra }),
      packed,
      "The account or provider policy prevents URL storage. Preserve inline bytes without fabricating an expiration.",
    );
  }
  // Sources checked 2026-12-18 · img.router.edit
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield unary(
    "remove-background",
    edit,
    { model: "fixture/background-removal", input_references: [ref(source)] },
    generation([picture(png("layer"))], "Fixture"),
    "A synthetic image-only provider represents the prompt-free tool profile.",
  );
  // Sources checked 2026-12-18 · img.router.fallback
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation#streaming-image-generation
  yield unary(
    "json-fallback",
    "img.router.fallback",
    style(seed, { stream: true, response_format: "url" }),
    generation([picture(jpeg, "image/jpeg")], "Bytedance"),
    "The endpoint advertises supports_streaming=false. A JSON fallback cannot prove early delivery.",
  );
}

function* stillsAspect(): Plan {
  const ratios = [
    "1:1",
    "1:2",
    "1:3",
    "1:4",
    "1:8",
    "2:1",
    "2:3",
    "3:1",
    "2.35:1",
    "3:2",
    "3:4",
    "4:1",
    "4:3",
    "4:5",
    "5:2",
    "5:4",
    "5:7",
    "7:5",
    "8:1",
    "9:16",
    "16:9",
    "9:19.5",
    "19.5:9",
    "9:20",
    "20:9",
    "9:21",
    "21:9",
    "auto",
  ];
  const urlOnly = generation(
    [{ url: address, media_type: "image/png" }],
    "Bytedance",
    { expires_at },
  );
  for (const aspect_ratio of ratios)
    // Sources checked 2026-12-18 · img.router.request
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield unary(
      "aspect-" + aspect_ratio.replace(":", "-"),
      create,
      style(seed, {
        aspect_ratio,
        response_format: "url",
      }),
      urlOnly,
      "Adapter acceptance probe. A provider can clamp the requested ratio to its supported subset.",
    );
  for (const resolution of [
    "512",
    "768",
    "1K",
    "1.5K",
    "2K",
    "2.5K",
    "3.5K",
    "4K",
    "8K",
  ]) {
    // Sources checked 2026-12-18 · img.router.request
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield unary(
      "resolution-" + resolution,
      create,
      style(seed, { resolution, response_format: "url" }),
      urlOnly,
      "API-wide tier compatibility profile. No claim that one model can produce all tiers.",
    );
  }
  for (const size of ["2K", "2048x2048"])
    // Sources checked 2026-12-18 · img.router.request
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield unary(
      "size-" + size,
      create,
      style(seed, { size, seed: 0, response_format: "url" }),
      urlOnly,
    );
  for (const [format, bytes] of [
    ["webp", webp],
    ["jpeg", jpeg],
  ])
    for (const output_compression of [0, 100])
      // Sources checked 2026-12-18 · img.router.request
      // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
      yield unary(
        "format-" + format + "-" + output_compression,
        create,
        style(openai, {
          output_compression,
          output_format: format,
          background: "opaque",
          response_format: "b64_json",
        }),
        generation([picture(bytes, "image/" + format)], "OpenAI"),
      );
}

function* routing(): Plan {
  for (const [label, model, provider, display] of [
    [
      "priority",
      openai,
      {
        order: ["openai"],
        only: ["openai"],
        allow_fallbacks: false,
        data_collection: "deny",
        options: { openai: { moderation: "low" } },
      },
      "OpenAI",
    ],
    [
      "flux",
      flux,
      {
        sort: { by: "price", partition: "none" },
        allow_fallbacks: true,
        options: {
          "black-forest-labs": { steps: 40, guidance: 3, safety_tolerance: 0 },
        },
      },
      "Black Forest Labs",
    ],
    ["reroute", seed, { sort: "latency", ignore: ["azure"] }, "Bytedance"],
    [
      "grounding",
      "microsoft/mai-image-2.7",
      { options: { azure: { web_grounding: true } } },
      "Azure",
    ],
    [
      "mask",
      "black-forest-labs/flux-3-1-image",
      { options: { "black-forest-labs": { mask: pngURI(png("binary")) } } },
      "Black Forest Labs",
    ],
    [
      "layout",
      "recraft/recraft-v3",
      {
        options: {
          recraft: {
            text_layout: [
              {
                text: "Harbor",
                bbox: [
                  [0.1, 0.1],
                  [0.9, 0.1],
                  [0.9, 0.4],
                  [0.1, 0.4],
                ],
              },
            ],
          },
        },
      },
      "Recraft",
    ],
  ] as [string, string, Obj, string][]) {
    const body = style(model, {
      provider,
      trace: tracing,
      user: "guest42",
      session_id: "request-body-session",
      ...(label === "mask"
        ? { input_references: [ordered[0]], quality: "high" }
        : {}),
    });
    // Sources checked 2026-12-18 · img.router.request
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield single(
      name("routing-" + label),
      create,
      routerTarget(model),
      same(
        routerRequest("json", body, { "x-session-id": "header-session" }),
        generation([picture(png(22))], display),
      ),
    );
  }
  yield* routingReject();
}

function* routingReject(): Plan {
  for (const [key, model, extra] of [
    ["count", openai, { n: 0 }],
    ["over", openai, { n: 11 }],
    ["session", openai, { session_id: "a".repeat(257) }],
    ["quality", "black-forest-labs/flux-3-1-image", { quality: "medium" }],
    ["pixels", "x-ai/grok-imagine-image-2.0", { size: square }],
    ["dimensions", openai, { size: square, aspect_ratio: "16:9" }],
    ["mismatch", seed, { size: "2048x2048", resolution: "4K" }],
    ["alpha", openai, { background: "transparent", output_format: "jpeg" }],
    [
      "too-many-images",
      openai,
      { input_references: Array(17).fill(ref(source)) },
    ],
    [
      "bbox",
      seed,
      { input_references: [{ ...ref(source), bbox: [0, 0, 10, 10] }] },
    ],
  ] as [string, string, Obj][])
    // Sources checked 2026-12-18 · img.router.request
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield unary(
      "reject-" + key,
      create,
      style(model, extra),
      error("Incompatible parameters."),
    );
  for (const [limit_source, code, extra] of [
    ["openrouter_in_flight_budget", 402, { "retry-after": "18" }],
    ["openrouter_credits", 402, {}],
    ["openrouter_key_limit", 403, {}],
  ] as [string, number, Headers][])
    // Sources checked 2026-12-18 · img.router.limits
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation#handling-402-and-403-billing-errors
    yield* variants(
      name("billing-" + limit_source),
      "img.router.limits",
      both,
      routerTarget(openai),
      (mode) =>
        same(
          routerRequest(mode, style(openai)),
          error("Spending limit.", code, { limit_source }, extra),
          mode === "sse" ? { control: "rejected" } : undefined,
        ),
    );
}

function* streaming(): Plan {
  for (const [name, extra] of Object.entries({
    generate: {},
    edit: modified,
    overlay: { ...modified, markup: ref(markup.image_url) },
    tracing: {
      session_id: "p".repeat(256),
      user: "user17",
      trace: tracing,
      provider: {
        only: ["openai"],
        options: { openai: { moderation: "auto" } },
      },
    },
  })) {
    const tags = name === "edit" || name === "overlay" ? edit : create;
    const body = style(openai, {
      ...extra,
      response_format: "url",
      output_format: "png",
    });
    const request = routerRequest("sse", body);
    const image = tags === edit ? png("edited") : png(54);
    const livePreview = routerStream(png(52), png(53), image);
    // Sources checked 2026-12-18 · img.router.edit img.router.request img.router.stream
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield dialogue(
      "image/router/preview-" + name,
      tags + " " + events,
      "sse",
      routerTarget(openai),
      [same(request, livePreview, heldMedia(png(52), png(53)))],
      "Synthetic preview-capable origin. OpenRouter does not accept an explicit partial_images field.",
    );
    // Sources checked 2026-12-18 · img.router.edit img.router.request img.router.stream
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield dialogue(
      "image/router/actual-profile-" + name,
      tags + " " + events,
      "sse",
      routerTarget(openai),
      [
        same(
          request,
          stream(
            "sse",
            [comment(""), comment(""), terminal(image), done],
            { fragment: true },
            heads,
          ),
          {
            control: "terminal-only",
          },
        ),
      ],
      "Current GPT Image profile delivers keepalives and one final image. This is not a timing assertion.",
    );
  }
  yield* streamingSvg();
}

function* streamingSvg(): Plan {
  const failure = data({
    type: "error",
    error: {
      message: "Render failed.",
      code: "server_error",
      type: "server_error",
      param: null,
    },
  });
  const posting = routerRequest("sse", style(openai));
  // Sources checked 2026-12-18 · img.router.stream
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield dialogue(name("failure"), events, "sse", routerTarget(openai), [
    same(posting, stream("sse", [comment(""), failure, done]), {
      control: "no-output",
    }),
  ]);
  // Sources checked 2026-12-18 · img.router.stream live.failure
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield dialogue(
    name("failure-late"),
    events + " live.failure",
    "sse",
    routerTarget(openai),
    [
      same(
        posting,
        stream("sse", [
          preview(png(40), 0),
          preview(png(41), 1),
          failure,
          done,
        ]),
        heldMedia(png(40), png(41)),
      ),
    ],
    "Synthetic preview provider with an in-band error.",
  );
  const svgInput = style("fixture/vector", { output_format: "svg" });
  const start =
    '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" fill="blue"/>';
  const finish = '<circle cx="10" cy="10" r="3" fill="white"/></svg>';
  const chunk = (phase: string, text: string) =>
    data({ type: "image_generation.text_chunk", phase, text });
  const vector = b64(start + finish);
  const frames = [
    chunk("reasoning", "Consider a <rect"),
    chunk("draft", start),
    chunk("content", start),
    chunk("content", finish),
    terminal(vector, "image/svg+xml"),
    done,
  ];
  // Sources checked 2026-12-18 · img.router.text
  // https://openrouter.ai/openapi.json
  yield dialogue(
    name("svg-content"),
    "img.router.text",
    "sse",
    routerTarget(svgInput.model),
    [
      same(
        routerRequest("sse", svgInput),
        stream("sse", frames, { fragment: true }, header("Fixture")),
        live(signal("<rect", "code"), signal("<circle", "code")),
      ),
    ],
    "A synthetic SVG endpoint emits markup. Only content deltas qualify. Draft and reasoning repeat the same marker.",
  );
  // Sources checked 2026-12-18 · img.router.request
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield unary(
    "svg",
    create,
    svgInput,
    generation([picture(vector, "image/svg+xml")], "Fixture"),
  );
}

const splitOptions = (max_images?: number) => ({
  provider: {
    options: {
      seed: {
        layer_decomposition: true,
        ...(max_images === undefined
          ? {}
          : { layer_decomposition_options: { max_images } }),
      },
    },
  },
});
function* decomposition(): Plan {
  const text_recognition = {
    text: "North Pier\n09:35",
    lines: [
      {
        bounding_box: box,
        runs: [
          {
            text: "North",
            style: {
              similar_font_family: "Sans",
              bold: true,
              font_size: 12.5,
              foreground_color: "#FFFFFF",
            },
          },
          { text: " Pier", style: { bold: false } },
        ],
      },
      { runs: [{ text: "09:35" }] },
    ],
  };
  const base = picture(png(42), "image/png", {
    layer: { background: "opaque", name: "Canvas", z_index: 0 },
  });
  const label = picture(png(-41), "image/png", {
    layer: {
      background: "transparent",
      name: "Label",
      description: "The schedule",
      z_index: 1,
      bounding_box: box,
      text_recognition,
    },
  });
  const emblem = picture(png(-42), "image/png", { layer: { z_index: 2 } });
  for (const max of [2, 3, 16]) {
    const q = style(seed, {
      ...splitOptions(max),
      input_references: [ref(source)],
      prompt: "Separate into layers.",
      ...(max === 2 ? {} : { n: 1 }),
    });
    // Sources checked 2026-12-18 · img.router.layers img.router.edit
    // https://openrouter.ai/openapi.json
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield unary(
      "layers-" + max,
      layers + " " + edit,
      q,
      generation(max === 2 ? [base, label] : [base, label, emblem], "Seed"),
      "Provider-specific layer schema. Fewer than the upper bound may be present.",
    );
  }
  for (const [key, shape] of Object.entries({
    missing: splitOptions(),
    under: splitOptions(1),
    over: splitOptions(17),
    multiple: { ...splitOptions(4), n: 2 },
  }))
    // Sources checked 2026-12-18 · img.router.layers
    // https://openrouter.ai/openapi.json
    yield unary(
      "layers-bad-" + key,
      layers,
      style(seed, { ...modified, ...shape }),
      error("Invalid layer options."),
    );
}

function* asynchronous(): Plan {
  const path = api + "/jobs";
  const polling_url = "https://openrouter.ai" + path + "/" + id;
  const job = { id, generation_id: id, polling_url };
  const poll = request(path + "/" + id, undefined, { method: "GET" });
  const queued = { ...job, status: "pending" };
  const started = { ...job, status: "in_progress" };
  const result = {
    ...job,
    status: "completed",
    urls: [address, address.replace("flag", "second")],
    expires_at,
    usage: charges,
  };
  const failed = {
    ...job,
    status: "failed",
    error: "Provider rejected the job.",
  };
  const create = style(seed, {
    n: 2,
    response_format: "url",
    input_references: [ref(source)],
  });
  for (const [key, outcome] of Object.entries({
    success: result,
    failure: failed,
    late: result,
  })) {
    // Sources checked 2026-12-18 · img.router.job
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield dialogue(
      name("job-" + key),
      jobs,
      "json",
      routerTarget(seed),
      [
        same(request(path, create), json(queued, 202)),
        same(poll, json(queued)),
        same(poll, json(started)),
        ...(key === "late" ? [same(poll, json(started))] : []),
        same(poll, json(outcome)),
        ...(key === "failure"
          ? []
          : [same(poll, error("The stored job has expired.", 404))]),
      ],
      "The fixture provider advances its job clock independently. A cancellation deadline may race with delivery.",
    );
  }
  // Sources checked 2026-12-18 · img.router.job
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield dialogue(name("job-assume-url"), jobs, "json", routerTarget(seed), [
    same(
      request(path, style(seed, { response_format: "b64_json" })),
      json({ id, polling_url, status: "pending" }, 202),
    ),
    same(
      poll,
      json({
        id,
        polling_url,
        status: "completed",
        urls: [address],
        expires_at,
      }),
    ),
  ]);
  for (const [key, extra] of Object.entries({
    retention: storage,
    stream: { stream: true },
    layers: splitOptions(2),
    account: {},
    large: { input_references: [ref(pngURI(paddedPNG(6000000)))] },
  }))
    // Sources checked 2026-12-18 · img.router.job
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield single(
      name("job-reject-" + key),
      jobs,
      routerTarget(seed),
      same(
        request(path, style(seed, extra)),
        error("Job requires URL delivery with supported inputs."),
      ),
      "The storage-disabled account and inline size ceiling are fixture policies. They do not define a universal size limit.",
    );
}

function* discovery(): Plan {
  const path = api + "/models";
  const endpoints = path + "/" + seed + "/endpoints";
  const supported_parameters = {
    resolution: { type: "enum", values: ["1K", "2K", "4K"] },
    input_references: { type: "range", min: 0, max: 14 },
    seed: { type: "boolean" },
  };
  const input_modalities = [
    { type: "text" },
    {
      type: "image",
      supported_inputs: {
        references: { type: "integer", min: 0, max: 14 },
      },
    },
  ];
  const output_modalities = [
    {
      type: "image",
      streaming: false,
      supported_parameters: {
        resolution: supported_parameters.resolution,
        seed: { type: "integer" },
      },
    },
  ];
  const entry = {
    id: seed,
    name: "Seedream 4.5",
    description: "Reference-capable image model.",
    created,
    architecture: {
      input_modalities: ["text", "image"],
      output_modalities: ["image"],
    },
    supported_parameters,
    supports_streaming: false,
    input_modalities,
    output_modalities,
    endpoints,
  };
  const endpoint = {
    provider_name: "Bytedance",
    provider_slug: "bytedance",
    provider_tag: "bytedance",
    input_image_role: "reference",
    supports_streaming: false,
    supported_parameters,
    allowed_passthrough_parameters: [],
    input_modalities,
    output_modalities,
    pricing: [{ billable: "output_image", unit: "image", cost_usd: 0.05 }],
  };
  const alternate = {
    ...endpoint,
    provider_name: "Fixture",
    provider_tag: null,
    provider_slug: "fixture",
    supported_parameters: {
      input_references: { type: "range", min: 1, max: 2 },
    },
    input_image_role: "edit",
    input_modalities: [
      {
        type: "image",
        supported_inputs: { references: { type: "integer", min: 1, max: 2 } },
      },
    ],
    output_modalities: [
      { type: "image", streaming: false, supported_parameters: {} },
    ],
    allowed_passthrough_parameters: ["steps"],
  };
  // Sources checked 2026-12-18 · img.router.discovery
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation#via-the-image-models-api
  // https://openrouter.ai/openapi.json
  yield dialogue(
    name("models"),
    "img.router.discovery",
    "json",
    routerTarget(seed),
    [
      same(
        request(path, undefined, { method: "GET" }),
        json({ data: [entry] }),
      ),
      same(
        request(endpoints, undefined, { method: "GET" }),
        json({ id: seed, endpoints: [endpoint, alternate] }),
      ),
    ],
    "The second synthetic provider only accepts edits. Do not project the model-level union onto both endpoints.",
  );
}

export function* openRouterImages(): Plan {
  yield* stills();
  yield* routing();
  yield* streaming();
  yield* decomposition();
  yield* asynchronous();
  yield* discovery();
}
