import { json, request, type Headers, type Obj, type Reply } from "../contract";
import { same, single, type Plan } from "../examples";
import { codexBase } from "../clients/codex-target";
import {
  ascii,
  info,
  reference as turn,
  turnId,
} from "../clients/codex/common";
import { openaiError } from "../fixtures/errors";
import { jpeg, png, pngURI, uri } from "../fixtures/media";
import {
  animation,
  created,
  gif,
  imageTarget,
  instruction,
  prompt,
  reference,
  sourceId,
  square,
  type Operation,
} from "./common";

const model = "gpt-image-2";
const target = imageTarget(model, { base: codexBase });
const tag = "img.codex";
const routing = "img.codex.headers";
const metadataTag = "img.codex.metadata";
const required = { "x-codex-image-turn-id": turnId };
const headers = {
  ...required,
  originator: "codex_cli_rs",
  [info]: ascii(turn),
};
const outer = { "x-request-id": "req_outer_14" };
const inner = { "x-codex-imagegen-request-id": "req_raster_22" };
const identifiers = { ...outer, ...inner };
const source = (op: Operation, options: Obj = {}) => ({
  model,
  prompt: op === "edit" ? instruction : prompt,
  background: "opaque",
  quality: "auto",
  size: "auto",
  ...(op === "edit" ? { images: [reference] } : {}),
  ...options,
});
const response = (
  data: Obj[],
  extra: Obj = {},
  received: Headers = identifiers,
) =>
  json(
    {
      created,
      data,
      background: "opaque",
      size: square,
      ...extra,
    },
    200,
    received,
  );
const output = (b64_json: string, i = 0) => ({
  b64_json,
  generation_id: "gen-image-" + i,
  image_metadata: {
    entries: [{ name: "choice", value: i }],
    experimental: { weight: 0.75, coarse: false, hints: [null, "蓝"] },
  },
});
function client(
  id: string,
  tags: string,
  op: Operation,
  body: Obj,
  reply: Reply,
  h: Headers = headers,
  ...[direct = true, note]: [direct?: boolean, note?: string]
) {
  const path = "/images/" + (op === "edit" ? "edits" : "generations");
  const absentHeaders = Object.keys(headers).filter((key) => !(key in h));
  const up = request(codexBase + path, body, { headers: h, absentHeaders });
  const down = direct ? up : { ...up, path: "/v1" + path };
  const pair = same(down, reply, undefined, up);
  const missing = Object.keys(identifiers).filter(
    (key) => !reply.headers?.[key],
  );
  return single(
    "image/codex/" + id,
    tags,
    target,
    { ...pair, expected: { ...reply, absentHeaders: missing } },
    note,
  );
}

function* calls(): Plan {
  for (const op of ["generation", "edit"] as const) {
    for (const direct of [false, true])
      for (const background of ["opaque", "transparent"]) {
        const bytes =
          background === "transparent"
            ? png("layer")
            : op === "edit"
              ? png("edited")
              : png(3);
        // Sources checked 2026-12-18 · img.codex img.codex.headers
        // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/ext/image-generation/src/backend.rs
        // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs
        // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs
        yield client(
          op + "-" + direct + "-" + background,
          tag + " " + routing,
          op,
          source(op, { background }),
          response([output(bytes)], { background }),
          headers,
          direct,
        );
      }
    for (const [name, options, bytes] of [
      ["no-fields", {}, gif(9, 20)],
      ["only-count", { frame_count: 2 }, gif(2, 20)],
      ["only-delay", { frame_duration_ms: 20 }, gif(9, 2)],
      ["both", { frame_count: 16, frame_duration_ms: 2000 }, gif(16, 200)],
    ] as const) {
      // Sources checked 2026-12-18 · img.codex
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/ext/image-generation/src/backend.rs
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs
      yield client(
        op + "-gif-" + name,
        tag,
        op,
        source(op, { prompt: animation, output_format: "gif", ...options }),
        response([output(bytes)], { output_format: "gif" }),
      );
    }
    for (const [name, h] of Object.entries({
      minimal: required,
      noMeta: { ...required, originator: "custom_cli" },
      noOrigin: { ...required, [info]: ascii(turn) },
    })) {
      // Sources checked 2026-12-18 · img.codex.headers
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs
      yield client(
        op + "-headers-" + name,
        routing,
        op,
        source(op),
        response([output(png(4))]),
        h,
      );
    }
    for (const [key, received] of Object.entries({
      outer,
      inner,
      both: identifiers,
      neither: {},
    })) {
      // Sources checked 2026-12-18 · img.codex.headers
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs
      yield client(
        op + "-request-id-" + key,
        routing,
        op,
        source(op),
        response(
          [output(png(6))],
          { quality: "future-quality", output_format: "png" },
          received,
        ),
      );
      // Sources checked 2026-12-18 · img.codex.headers
      // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs
      yield client(
        op + "-request-id-error-" + key,
        routing,
        op,
        source(op),
        openaiError(
          "json",
          "Image rendering quota exceeded.",
          null,
          "rate_limit_exceeded",
          429,
          "rate_limit_error",
          {
            ...received,
            "retry-after": "15",
          },
        ),
      );
    }
  }
  yield* callsEditFive();
}

function* callsEditFive(): Plan {
  const inputs = [
    reference,
    { image_url: uri("image/jpeg", jpeg) },
    sourceId,
    { image_url: pngURI(png(8)) },
    reference,
  ];
  // Sources checked 2026-12-18 · img.codex
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/ext/image-generation/src/backend.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs
  yield client(
    "edit-five",
    tag,
    "edit",
    source("edit", { images: inputs }),
    response([output(png("edited"))]),
  );
  // Sources checked 2026-12-18 · img.codex
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/ext/image-generation/src/backend.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs
  yield client(
    "edit-file",
    tag,
    "edit",
    source("edit", { images: [sourceId] }),
    response([output(png(12))]),
  );
  // Sources checked 2026-12-18 · img.codex
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/ext/image-generation/src/backend.rs
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs
  yield client(
    "edit-minimal",
    tag,
    "edit",
    { model, prompt: instruction, images: [reference, sourceId] },
    json({ created, data: [{ b64_json: png("edited") }] }),
    required,
    true,
    "ImagesClient allows omitted background and size. The normal CLI path includes them.",
  );
}

const reason =
  "The Codex decoder can disregard invalid or large metadata locally. The upstream data array must reach the client unchanged.";

function* details(): Plan {
  const control = source("generation");
  for (const [key, data] of Object.entries({
    empty: [],
    missing: [{ generation_id: "image-0", image_metadata: {} }],
  }))
    // Sources checked 2026-12-18 · img.codex.metadata img.codex.headers
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs#L96-L139
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs#L194-L350
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs
    yield client(
      "metadata-" + key,
      metadataTag + " " + routing,
      "generation",
      control,
      response(data),
      headers,
      true,
      "The origin returns HTTP 200. Keep the original body and dedicated request ID for client-side error handling.",
    );
  const objects = [
    output(png(1), 1),
    output(png(2), 2),
    { b64_json: png(3) },
    { b64_json: png(4), generation_id: null },
    ...[{}, null, [], 0, false, "unknown"].map((image_metadata, n) => ({
      b64_json: png(n + 5),
      image_metadata,
    })),
  ];
  // Sources checked 2026-12-18 · img.codex.metadata
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs#L96-L139
  // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs#L194-L350
  yield client(
    "metadata-mixed",
    metadataTag,
    "generation",
    { ...control, n: objects.length },
    response(objects),
    headers,
    true,
    reason,
  );
  for (const depth of [23, 24, 25, 36]) {
    let nested: unknown = "opaque";
    for (let n = 1; n < depth; n++)
      nested = n % 2 ? [nested] : { item: nested };
    const data = [{ ...output(png(7)), image_metadata: { payload: nested } }];
    // Sources checked 2026-12-18 · img.codex.metadata
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs#L96-L139
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs#L194-L350
    yield client(
      "metadata-depth-" + depth,
      metadataTag,
      "generation",
      control,
      response(data),
      headers,
      true,
      reason,
    );
  }
  for (const bytes of [1048575, 1048576, 1048577]) {
    const overhead = Buffer.byteLength(JSON.stringify({ data: "" }));
    const image_metadata = { data: "x".repeat(bytes - overhead) };
    // Sources checked 2026-12-18 · img.codex.metadata
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs#L96-L139
    // https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs#L194-L350
    yield client(
      "metadata-size-" + bytes,
      metadataTag,
      "generation",
      control,
      response([{ ...output(png(9)), image_metadata }]),
      headers,
      true,
      reason,
    );
  }
}

export function* codexImages(): Plan {
  yield* calls();
  yield* details();
}
