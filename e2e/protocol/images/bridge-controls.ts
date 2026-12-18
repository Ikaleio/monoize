import {
  type Target,
  both,
  data,
  done,
  json,
  named,
  request,
  specimen,
  stream,
  type Obj,
} from "../contract";
import { dialogue, noUpstream, route, single, type Plan } from "../examples";
import {
  b64,
  inline,
  jpeg,
  jpegDraft,
  landscape,
  png,
  pngURI,
  webpTransparent,
  webpTransparentDraft,
} from "../fixtures/media";
import { text, visitor } from "../gemini/common";
import {
  identifier,
  matches,
  oneOf,
  optional,
  pngMask,
  unixTime,
} from "../match";
import { banana, baseImage, binary } from "./banana";
import {
  attachment,
  created,
  editPath,
  fields,
  generatePath,
  heldMedia,
  imageTarget,
  instruction,
  mask,
  markup,
  pixels,
  prompt,
  reference,
  square,
  sun,
} from "./common";
import { gpt } from "./replicate";
import { preview, ref, routerRequest, routerTarget } from "./router";
import {
  goal,
  bridge,
  streamControl,
  routerModel,
  later,
  detail,
  pricing,
  shape,
  common,
} from "./bridge-common";

const masks = (
  type: "binary" | "alpha",
  representation: "data-url" | "base64",
) => {
  const encoded = png(type);
  return pngMask({
    scheme: type,
    representation,
    width: 1024,
    height: 1024,
    encodedExample: representation === "base64" ? encoded : pngURI(encoded),
  });
};

export function* masked(): Plan {
  const tags = "img.cross.mask img.cross.edit";
  const settings = {
    responseModalities: ["IMAGE"],
    responseFormat: { image: { mimeType: "IMAGE_PNG" } },
  };
  const google = (mask: Obj) => ({
    contents: [visitor(baseImage(), mask, text(instruction))],
    generationConfig: settings,
  });
  const uri = "/v1beta/models/" + banana + ":generateContent";
  const googleWire = (mask: Obj) =>
    request(uri, google(mask), { auth: "x-goog-api-key" });
  const maskedImage = (value: unknown) =>
    request(editPath, {
      model: banana,
      prompt: instruction,
      output_format: "png",
      images: [reference],
      mask: { image_url: value },
    });
  const googleReply = (id: unknown, sign: boolean) =>
    json({
      modelVersion: banana,
      responseId: id,
      candidates: [
        {
          index: 0,
          finishReason: "STOP",
          content: {
            role: "model",
            parts: [
              {
                ...inline("image/png", goal),
                ...(sign ? { thoughtSignature: b64("google-signed") } : {}),
              },
            ],
          },
        },
      ],
    });
  const asGoogle = {
    imageMetadata: { referenceType: "MASK" },
    inlineData: {
      mimeType: "image/png",
      data: masks("binary", "base64"),
    },
  };
  yield* maskedGoogleInset(tags, settings, uri);
  const file = request(editPath, undefined, {
    multipart: [
      ...fields({ model: banana, prompt: instruction, output_format: "png" }),
      pixels(),
      attachment("mask", png("alpha")),
    ],
  });
  for (const [name, client] of Object.entries({
    json: maskedImage(mask.image_url),
    multipart: file,
  })) {
    // Sources checked 2026-12-18 · img.cross.mask img.cross.edit
    // https://aistudio.google.com/docs/image-generation?generate-content=true#hard-mask-editing
    // https://developers.openai.com/api/docs/guides/image-generation#mask-requirements
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield single(
      bridge + "mask-to-google-" + name,
      tags,
      route("gemini", banana),
      {
        client,
        upstream: googleWire(asGoogle),
        offered: googleReply("provider-image-17", true),
        expected: json({
          created: unixTime(),
          data: [{ b64_json: goal }],
          output_format: "png",
          model: banana,
        }),
      },
      "Convert transparent pixels to editable white pixels. The normalized example and the region are both in the transcript.",
    );
  }
  for (const style of ["binary", "threshold"] as const) {
    // Sources checked 2026-12-18 · img.cross.mask img.cross.edit
    // https://aistudio.google.com/docs/image-generation?generate-content=true#hard-mask-editing
    // https://developers.openai.com/api/docs/guides/image-generation#mask-requirements
    // https://developers.openai.com/api/reference/resources/images/methods/edit
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
    yield single(
      bridge + "mask-to-images-" + style,
      tags,
      imageTarget(banana),
      {
        client: googleWire(binary(png(style))),
        upstream: maskedImage(masks("alpha", "data-url")),
        offered: json({
          created,
          data: [{ b64_json: goal }],
          output_format: "png",
          model: banana,
        }),
        expected: googleReply(identifier("new-image-response"), false),
      },
      "In this same-model profile a binary Google mask maps white pixels to alpha zero. Preserve protected pixels.",
    );
  }
}

function* maskedGoogleInset(
  tags: string,
  settings: {
    responseModalities: string[];
    responseFormat: { image: { mimeType: string } };
  },
  uri: string,
): Plan {
  const width = 1536,
    height = 1024;
  const wide = png(1, width, height);
  const window = png("inset-binary", width, height);
  const cut = pngURI(png("inset-alpha", width, height));
  const result = png("inset-result", width, height);
  const open = (value: unknown) =>
    request(editPath, {
      model: banana,
      prompt: "Recolor the selected shape.",
      output_format: "png",
      images: [{ image_url: pngURI(wide) }],
      mask: { image_url: value },
    });
  const g = (value: unknown) =>
    request(
      uri,
      {
        contents: [
          visitor(
            baseImage(wide),
            {
              imageMetadata: { referenceType: "MASK" },
              inlineData: { mimeType: "image/png", data: value },
            },
            text("Recolor the selected shape."),
          ),
        ],
        generationConfig: settings,
      },
      { auth: "x-goog-api-key" },
    );
  const reply = (responseId: unknown, signed: boolean) =>
    json({
      responseId,
      modelVersion: banana,
      candidates: [
        {
          index: 0,
          finishReason: "STOP",
          content: {
            role: "model",
            parts: [
              {
                ...inline("image/png", result),
                ...(signed ? { thoughtSignature: b64("inset-render") } : {}),
              },
            ],
          },
        },
      ],
    });
  const packet = (created: unknown) =>
    json({
      created,
      data: [{ b64_json: result }],
      output_format: "png",
      model: banana,
    });
  // Sources checked 2026-12-18 · img.cross.mask img.cross.edit
  // https://aistudio.google.com/docs/image-generation?generate-content=true#hard-mask-editing
  // https://developers.openai.com/api/docs/guides/image-generation#mask-requirements
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield single(bridge + "mask-to-google-inset", tags, route("gemini", banana), {
    client: open(cut),
    upstream: g(
      pngMask({
        scheme: "binary",
        region: "inset",
        representation: "base64",
        width,
        height,
        encodedExample: window,
      }),
    ),
    offered: reply("wide", true),
    expected: packet(unixTime()),
  });
  // Sources checked 2026-12-18 · img.cross.mask img.cross.edit
  // https://aistudio.google.com/docs/image-generation?generate-content=true#hard-mask-editing
  // https://developers.openai.com/api/docs/guides/image-generation#mask-requirements
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  yield single(bridge + "mask-to-images-inset", tags, imageTarget(banana), {
    client: g(window),
    upstream: open(
      pngMask({
        scheme: "alpha",
        region: "inset",
        representation: "data-url",
        width,
        height,
        encodedExample: cut,
      }),
    ),
    offered: packet(created),
    expected: reply(identifier("reply"), false),
  });
}

export function* incompatible(): Plan {
  const message = matches(
    "[Ii]mage|[Ff]ormat|[Uu]nsupported|[Mm]ask|[Mm]arkup|图片|格式|支持",
  );
  const expected = {
    status: 400,
    body: {
      error: {
        message,
        type: "invalid_request_error",
        code: optional(oneOf(null, matches(".+"))),
        param: optional(oneOf(null, matches(".+"))),
      },
    },
  };
  for (const mode of both)
    for (const [name, target, input] of [
      [
        "messages",
        route("messages", "claude-sonnet-4-6"),
        request(generatePath, {
          prompt,
          model: "claude-sonnet-4-6",
          ...streamControl(mode),
        }),
      ],
      [
        "markup",
        route("gemini", banana),
        request(editPath, {
          model: banana,
          prompt: instruction,
          images: [reference],
          markup,
          ...streamControl(mode),
        }),
      ],
      [
        "animation",
        route("gemini", banana),
        request(generatePath, {
          model: banana,
          prompt,
          output_format: "gif",
          frame_count: 5,
          ...streamControl(mode),
        }),
      ],
      [
        "unknown-file",
        route("replicate", gpt),
        request(editPath, {
          model: gpt,
          prompt: instruction,
          images: [{ file_id: "file-unreachable" }],
          ...streamControl(mode),
        }),
      ],
    ] as const)
      // Sources checked 2026-12-18 · img.cross.unsupported
      // https://developers.openai.com/api/docs/guides/image-generation
      // https://platform.claude.com/docs/en/api/messages/create
      yield specimen(
        bridge + "unsupported-" + name + "/" + mode,
        "img.cross.unsupported",
        mode,
        target,
        noUpstream("deny", input, expected),
        "No authorized artifact resolver or equivalent target operation is available.",
      );
}

export function* controls(): Plan {
  const createdTarget = imageTarget(sun, { models: { [routerModel]: sun } });
  const toRouter = {
    ...routerTarget(routerModel),
    models: { [sun]: routerModel },
  };
  const tag = "img.cross.controls";
  for (const [label, format, background, picture, draft] of [
    ["wide", "jpeg", "opaque", landscape, undefined],
    ["compressed", "jpeg", "opaque", jpeg, jpegDraft],
    ["alpha", "webp", "transparent", webpTransparent, webpTransparentDraft],
    ["markup", "png", "opaque", goal, later],
  ] as const) {
    const edit = label === "markup";
    const size = label === "wide" ? "1536x1024" : square;
    const details = {
      size,
      quality: "high",
      background,
      output_format: format,
    };
    const params = {
      ...details,
      ...(format === "png" ? {} : { output_compression: 73 }),
      prompt: edit ? instruction : prompt,
    };

    for (const mode of both) {
      if (mode === "sse" && !draft) continue;
      const input = request(edit ? editPath : generatePath, {
        model: sun,
        ...params,
        ...(edit ? { images: [reference], markup } : {}),
        ...(mode === "sse" ? { stream: true, partial_images: 2 } : {}),
      });
      const router = routerRequest(mode, {
        model: routerModel,
        ...params,
        ...(edit
          ? {
              input_references: [ref(reference.image_url)],
              markup: ref(markup.image_url),
            }
          : {}),
      });
      const usage = detail(edit);
      const typical = pricing(edit);
      const upstreamBill = {
        ...typical,
        prompt_tokens_details: usage.input_tokens_details,
      };
      const { direct, routerReply } = renderReplies(
        mode,
        edit,
        picture,
        draft,
        format,
        details,
        usage,
      );
      const observation =
        mode === "sse" ? heldMedia(draft!, picture) : undefined;
      // Sources checked 2026-12-18 · img.cross.controls
      // https://developers.openai.com/api/reference/resources/images/methods/generate
      // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
      // https://developers.openai.com/api/reference/resources/images/methods/edit
      yield dialogue(
        bridge + "raster-to-router/" + label + "/" + mode,
        tag,
        mode,
        toRouter,
        [
          {
            client: input,
            upstream: router,
            offered: routerReply(upstreamBill),
            expected: direct(false),
            observation,
          },
        ],
        "The provider extension supplies a token breakdown. A preview must arrive before the withheld final raster.",
      );
      // Sources checked 2026-12-18 · img.cross.controls
      // https://developers.openai.com/api/reference/resources/images/methods/generate
      // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
      // https://developers.openai.com/api/reference/resources/images/methods/edit
      yield dialogue(
        bridge + "raster-to-images/" + label + "/" + mode,
        tag,
        mode,
        createdTarget,
        [
          {
            client: router,
            upstream: input,
            offered: direct(true),
            expected: routerReply(typical),
            observation,
          },
        ],
      );
    }
  }
  yield* orderedImages(tag, createdTarget, toRouter);
}
function* orderedImages(
  tag: string,
  createdTarget: Target,
  toRouter: Target,
): Plan {
  const options = { prompt, n: 2, ...shape };
  const pictures = [png(43), png(11)];
  const q = request(generatePath, { ...options, model: sun });
  const router = routerRequest("json", { ...options, model: routerModel });
  const batch = json({
    created,
    model: sun,
    ...shape,
    data: pictures.map((b64_json) => ({ b64_json })),
    usage: common,
  });
  const remote = json({
    created,
    data: pictures.map((b64_json) => ({ b64_json, media_type: "image/png" })),
    usage: pricing(false),
  });
  // Sources checked 2026-12-18 · img.cross.controls
  // https://developers.openai.com/api/reference/resources/images/methods/generate
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield single(bridge + "ordered-image-pair", tag, createdTarget, {
    client: router,
    upstream: q,
    offered: batch,
    expected: remote,
  });
  // Sources checked 2026-12-18 · img.cross.controls
  // https://developers.openai.com/api/reference/resources/images/methods/generate
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  // https://developers.openai.com/api/reference/resources/images/methods/edit
  yield single(
    bridge + "ordered-router-pair",
    tag,
    toRouter,
    { client: q, upstream: router, offered: remote, expected: batch },
    "The request has only text as input. All prompt tokens are text tokens.",
  );
}
function renderReplies(
  mode: "json" | "sse",
  edit: boolean,
  picture: string,
  draft: string | undefined,
  format: string,
  details: Obj,
  usage: Obj,
) {
  const names = edit ? "image_edit" : "image_generation";
  const direct = (known: boolean) =>
    mode === "json"
      ? json({
          created,
          model: sun,
          ...details,
          data: [{ b64_json: picture }],
          usage,
        })
      : stream("sse", [
          named({
            type: names + ".partial_image",
            b64_json: draft,
            partial_image_index: 0,
            created_at: known ? created : unixTime("preview"),
            ...details,
          }),
          named({
            type: names + ".completed",
            b64_json: picture,
            created_at: created + 2,
            model: sun,
            ...details,
            usage,
          }),
        ]);
  const routerReply = (usage: Obj) =>
    mode === "json"
      ? json({
          created,
          data: [{ media_type: "image/" + format, b64_json: picture }],
          usage,
        })
      : stream("sse", [
          preview(draft!, 0),
          data({
            type: "image_generation.completed",
            b64_json: picture,
            media_type: "image/" + format,
            created: created + 2,
            usage,
          }),
          done,
        ]);
  return { direct, routerReply };
}
