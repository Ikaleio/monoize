import { json, request, type Obj, type Reply } from "../contract";
import { dialogue, same, single, type Plan } from "../examples";
import { jpeg, png, pngURI, uri, webp } from "../fixtures/media";
import {
  created,
  editPath,
  generatePath,
  hosted,
  imageTarget,
  instruction,
  prompt,
} from "./common";

const model = "grok-imagine-image-2.0";
const endpoint = imageTarget(model);
const variant = "img.grok";
const deferred = "img.grok.defer";
const file = { file_id: "file-4" };
const fromURL = { url: hosted };
const inline = { url: pngURI(png(1)) };
const references = [
  fromURL,
  file,
  inline,
  { url: uri("image/webp", webp) },
  { url: uri("image/jpeg", jpeg) },
];
const url = (i: number) =>
  "https://example.invalid/result_" + i + ".jpg?sig=sample%2Fimage";
const jpegItem = { b64_json: jpeg, mime_type: "image/jpeg" };
const publicItem = { url: url(0), mime_type: "image/jpeg" };
const pngItem = { b64_json: png(61), mime_type: "image/png" };
const ticks = 312000027;
const ttl = 2592000;
const usage = (images = 0, n = 1) => {
  const input_tokens = 55 + 512 * images;
  const output_tokens = 78 + n * 960;
  return {
    cost_in_usd_ticks: ticks * n,
    input_tokens,
    output_tokens,
    total_tokens: input_tokens + output_tokens,
    input_tokens_details: {
      cached_tokens: 12,
      image_tokens: 512 * images,
      text_tokens: 55,
    },
    output_tokens_details: {
      text_tokens: 65,
      image_tokens: n * 960,
      reasoning_tokens: 13,
    },
  };
};
const form = (edit: boolean, extra: Obj = {}) => ({
  model,
  prompt: edit ? instruction : prompt,
  ...(edit ? { image: fromURL } : {}),
  ...extra,
});
const path = (edit: boolean) => (edit ? editPath : generatePath);
const success = (data: Obj[], images = 0) =>
  json({ data, usage: usage(images, data.length) });
const invalid = (message: string) =>
  json({ error: { code: "invalid_argument", message } }, 400);
const example = (id: string, edit: boolean, q: Obj, result: Reply) =>
  single(
    "image/grok/" + id,
    variant,
    endpoint,
    same(request(path(edit), q), result),
  );
const before = (edit: boolean) => (edit ? "edit-" : "generate-");

function* immediate(): Plan {
  for (const edit of [false, true]) {
    const name = before(edit);
    const sources = edit ? 1 : 0;
    // Sources checked 2026-12-18 · img.grok
    // https://docs.grok.com/developers/rest-api-reference/inference/images
    yield example(
      name + "default",
      edit,
      form(edit),
      success([publicItem], sources),
    );
    // Sources checked 2026-12-18 · img.grok
    // https://docs.grok.com/developers/rest-api-reference/inference/images
    yield example(
      name + "nullable",
      edit,
      form(edit, {
        n: null,
        user: null,
        response_format: null,
        deferred: null,
      }),
      json({
        data: [{ ...publicItem, storage_error: null, b64_json: null }],
        usage: {
          cost_in_usd_ticks: ticks,
          input_tokens: null,
          output_tokens: null,
          total_tokens: null,
        },
      }),
    );
    for (const aspect_ratio of [
      "1:1",
      "3:4",
      "4:3",
      "9:16",
      "16:9",
      "2:3",
      "3:2",
      "9:19.5",
      "19.5:9",
      "9:20",
      "20:9",
      "1:2",
      "2:1",
      "21:9",
      "5:2",
      "auto",
    ]) {
      // Sources checked 2026-12-18 · img.grok
      // https://docs.grok.com/developers/rest-api-reference/inference/images
      yield example(
        name + aspect_ratio.replace(":", "-"),
        edit,
        form(edit, { aspect_ratio, response_format: "url" }),
        success([publicItem], sources),
      );
    }
    for (const quality of ["auto", "low", "medium"])
      for (const resolution of ["1k", "1.5k", "2k"]) {
        // Sources checked 2026-12-18 · img.grok
        // https://docs.grok.com/developers/rest-api-reference/inference/images
        yield example(
          name + quality + "-" + resolution,
          edit,
          form(edit, {
            resolution,
            quality,
            response_format: "b64_json",
            user: "anon-42",
            deferred: false,
          }),
          success(
            [
              quality === "medium" || (edit && quality === "auto")
                ? pngItem
                : jpegItem,
            ],
            sources,
          ),
        );
      }
    for (const n of [1, 2, 10]) {
      // Sources checked 2026-12-18 · img.grok
      // https://docs.grok.com/developers/rest-api-reference/inference/images
      yield example(
        name + "count-" + n,
        edit,
        form(edit, { n }),
        success(
          Array.from({ length: n }, (_, i) => ({ ...publicItem, url: url(i) })),
          sources,
        ),
      );
    }
    for (const [id, extra] of Object.entries({
      over: { n: 11 },
      low: { n: 0 },
      quality: { quality: "high" },
      aspect: { aspect_ratio: "0:0" },
    }))
      // Sources checked 2026-12-18 · img.grok
      // https://docs.grok.com/developers/rest-api-reference/inference/images
      yield example(
        name + "reject-" + id,
        edit,
        form(edit, extra),
        invalid("Unsupported image option."),
      );
  }
  yield* immediateSource();
}

function* immediateSource(): Plan {
  for (const [id, image] of Object.entries({
    file,
    inline,
    url: fromURL,
    compat: { image_url: hosted },
    typed: { ...fromURL, type: "image_url" },
    nullable: { file_id: null, url: hosted },
    webp: { url: uri("image/webp", webp) },
  }))
    // Sources checked 2026-12-18 · img.grok
    // https://docs.grok.com/developers/rest-api-reference/inference/images
    yield example(
      "source-" + id,
      true,
      form(true, { image }),
      success([publicItem], 1),
    );
  for (const n of [2, 3, 5]) {
    const prompt =
      Array.from({ length: n }, (_, i) => "<IMAGE_" + i + ">").join(" then ") +
      ". Combine left to right.";
    // Sources checked 2026-12-18 · img.grok
    // https://docs.grok.com/developers/rest-api-reference/inference/images
    yield example(
      "multi-" + n,
      true,
      { model, prompt, images: references.slice(0, n) },
      success([publicItem], n),
    );
  }
  const images = [fromURL, file];
  for (const [key, fields] of Object.entries({
    both: { images, image: fromURL },
    conflict: { image: { ...file, ...fromURL } },
    missing: { image: {} },
    emptyList: { images: [] },
    six: { images: [...references, inline] },
  }))
    // Sources checked 2026-12-18 · img.grok
    // https://docs.grok.com/developers/rest-api-reference/inference/images
    yield example(
      "bad-source-" + key,
      true,
      { ...fields, model, prompt: instruction },
      invalid("Invalid edit references."),
    );
}

function* storage(): Plan {
  for (const edit of [false, true]) {
    const count = edit ? 1 : 0;
    const name = before(edit) + "storage-";
    const filename = "ferry.jpg";
    const file = { filename, file_id: "file_7" };
    const output = { filename, expires_after: ttl };
    const stored = { ...file, expires_at: created + ttl };
    for (const [key, storage_options, item] of [
      ["private", { filename }, { file_output: file }],
      ["expiry", { ...output, public_url: false }, { file_output: stored }],
      [
        "forever",
        { filename, expires_after: null },
        { file_output: { ...file, expires_at: null } },
      ],
      [
        "public",
        { ...output, public_url: true },
        {
          file_output: {
            ...stored,
            public_url: url(1),
            public_url_expires_at: created + ttl,
          },
        },
      ],
      [
        "short",
        { ...output, public_url: { expires_after: 3600 } },
        {
          file_output: {
            ...stored,
            public_url: url(1),
            public_url_expires_at: created + 3600,
          },
        },
      ],
      [
        "public-failed",
        { ...output, public_url: true },
        { file_output: { ...stored, public_url_error: "Signing failed." } },
      ],
      ["storage-failed", output, { storage_error: "Storage is unavailable." }],
    ] as [string, Obj, Obj][])
      // Sources checked 2026-12-18 · img.grok
      // https://docs.grok.com/developers/rest-api-reference/inference/images
      yield example(
        name + key,
        edit,
        form(edit, { storage_options }),
        success([{ ...publicItem, ...item }], count),
      );
    for (const [key, storage_options] of Object.entries({
      filename: { expires_after: 17 },
      ttl: { filename, expires_after: ttl + 1 },
    }))
      // Sources checked 2026-12-18 · img.grok
      // https://docs.grok.com/developers/rest-api-reference/inference/images
      yield example(
        name + "bad-" + key,
        edit,
        form(edit, { storage_options }),
        invalid("Invalid file storage options."),
      );
    const uploads = [
      "https://upload.invalid/first.jpg?s=demo%2Fone",
      "https://upload.invalid/second.jpg?s=demo%2Ftwo",
    ];
    // Sources checked 2026-12-18 · img.grok
    // https://docs.grok.com/developers/rest-api-reference/inference/images
    yield example(
      name + "external",
      edit,
      form(edit, { n: 2, output: { upload_urls: uploads } }),
      success(
        [{ ...publicItem }, { url: url(1), mime_type: "image/jpeg" }],
        count,
      ),
    );
    // Sources checked 2026-12-18 · img.grok
    // https://docs.grok.com/developers/rest-api-reference/inference/images
    yield example(
      name + "count-mismatch",
      edit,
      form(edit, { n: 1, output: { upload_urls: uploads } }),
      invalid("Provide one upload URL per requested image."),
    );
  }
}

function* poll(): Plan {
  for (const edit of [false, true]) {
    const name = "image/grok/deferred-" + before(edit);
    const request_id = "image-job-42";
    const submit = request(
      path(edit),
      form(edit, { deferred: true, response_format: "url" }),
    );
    const get = request("/v1/images/" + request_id, undefined, {
      method: "GET",
    });
    const pending = { request_id, status: "pending" };
    const begin = [
      same(submit, json({ request_id })),
      same(get, json(pending, 202)),
    ];
    // Sources checked 2026-12-18 · img.grok.defer
    // https://docs.grok.com/developers/rest-api-reference/inference/images
    yield dialogue(name + "done", deferred, "json", endpoint, [
      ...begin,
      same(get, json({ ...pending, data: null }, 202)),
      same(
        get,
        json({
          request_id,
          status: "done",
          data: [publicItem],
          usage: usage(edit ? 1 : 0),
        }),
      ),
    ]);
    for (const code of [
      "invalid_argument",
      "permission_denied",
      "failed_precondition",
      "service_unavailable",
      "internal_error",
    ])
      // Sources checked 2026-12-18 · img.grok.defer
      // https://docs.grok.com/developers/rest-api-reference/inference/images
      yield dialogue(
        name + code,
        deferred,
        "json",
        endpoint,
        [
          ...begin,
          same(
            get,
            json({
              request_id,
              status: "failed",
              error: { code, message: "Unable to finish." },
            }),
          ),
        ],
        "The poll completed successfully at the HTTP layer. Preserve the failed image status in the body.",
      );
    // Sources checked 2026-12-18 · img.grok.defer
    // https://docs.grok.com/developers/rest-api-reference/inference/images
    yield single(
      name + "base64",
      deferred,
      endpoint,
      same(
        request(
          path(edit),
          form(edit, { deferred: true, response_format: "b64_json" }),
        ),
        invalid("Deferred images require URL delivery."),
      ),
    );
  }
}

export function* grokImages(): Plan {
  yield* immediate();
  yield* storage();
  yield* poll();
}
