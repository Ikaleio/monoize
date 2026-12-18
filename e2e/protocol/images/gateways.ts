import {
  type Target,
  both,
  json,
  live,
  request,
  signal,
  type Mode,
  type Obj,
  type Upload,
} from "../contract";
import { same, single, variants, type Plan } from "../examples";
import { chat, chatAPI, chatCases } from "../fixtures/chat";
import {
  fieldPart,
  filePart,
  jpeg,
  png,
  pngURI,
  webp,
} from "../fixtures/media";
import { openaiError } from "../fixtures/errors";
import { routerProfile, routerWire } from "../chat/gateways";
import { vendor } from "../chat/vendors";
import {
  attachment,
  created,
  editPath,
  fields,
  form,
  generatePath,
  heldMedia,
  hosted,
  imagePair,
  imageTarget,
  instruction,
  pixels,
  prompt,
  reference,
  sourceId,
  square,
  url,
  type Operation,
  type Wire,
} from "./common";
import { ref } from "./router";

const first = png(76);
const second = png(77);
const attachments = [ref(pngURI(first)), ref(pngURI(second))];
const user = (content: string | Obj[]) => ({ role: "user", content });
const imageUsage = {
  prompt_tokens: 31,
  completion_tokens: 2250,
  total_tokens: 2281,
  completion_tokens_details: { image_tokens: 2240, reasoning_tokens: 5 },
};
const model = "google/gemini-3.1-flash-image-preview";
const caption = ["Blue", " background."];
const imagePairReply = (includeText: boolean) => ({
  message: {
    role: "assistant",
    content: includeText ? caption.join("") : null,
    images: attachments,
  },
  deltas: [
    ...(includeText ? [{ content: caption[0] }] : []),
    { images: [attachments[0]] },
    ...(includeText ? [{ content: caption[1] }] : []),
    { images: [attachments[1]] },
  ],
  gate: heldMedia(first, second),
  usage: imageUsage,
});

function* chatPictures(): Plan {
  const tag = "img.chat.router";
  const basic = {
    model,
    messages: [user(prompt)],
    modalities: ["text", "image"],
  };
  const q = {
    ...basic,
    modalities: ["image", "text"],
    image_config: { aspect_ratio: "1:1", image_size: "1K" },
  };
  for (const [name, input] of Object.entries({
    generate: q,
    once: { ...q, modalities: ["image"] },
    edit: {
      ...q,
      messages: [
        user([
          { type: "text", text: "Source." },
          ref(reference.image_url),
          { type: "text", text: instruction },
          ref(hosted),
        ]),
      ],
    },
    history: {
      ...q,
      messages: [
        user(prompt),
        {
          role: "assistant",
          content: "Here.",
          images: [ref(reference.image_url)],
        },
        user(instruction),
      ],
    },
  })) {
    // Sources checked 2026-12-18 · img.chat.router
    // https://openrouter.ai/openapi.json
    // https://github.com/OpenRouterTeam/ai-sdk-provider/blob/7a235a4cad7624ed60db913b96f5f0f6bd8c8d33/src/chat/index.ts#L1248-L1259
    yield* vendor(
      "router/images-" + name,
      tag,
      routerWire(chat(input, [], imagePairReply(name !== "once")), "Google"),
      routerProfile,
    );
  }
  const story = chat(q, caption, {
    message: {
      role: "assistant",
      content: caption.join(""),
      images: [attachments[0]],
    },
    deltas: [
      { content: "Blue", images: [attachments[0]] },
      { content: " background." },
    ],
    gate: live(signal(first, "media"), "background"),
    usage: imageUsage,
  });
  // Sources checked 2026-12-18 · img.chat.router
  // https://openrouter.ai/openapi.json
  // https://github.com/OpenRouterTeam/ai-sdk-provider/blob/7a235a4cad7624ed60db913b96f5f0f6bd8c8d33/src/chat/index.ts#L1248-L1259
  yield* vendor(
    "router/images-paired",
    tag,
    routerWire(story, "Google"),
    routerProfile,
  );
  yield* chatPicturesVercelChat(basic);
}

function* chatPicturesVercelChat(basic: {
  model: string;
  messages: { role: string; content: string | Obj[] }[];
  modalities: string[];
}): Plan {
  const vercel = "img.chat.vercel";
  for (const [name, messages] of Object.entries({
    text: [user(prompt)],
    edit: [
      user([ref(reference.image_url), { type: "text", text: instruction }]),
    ],
  })) {
    const input = { ...basic, messages };
    // Sources checked 2026-12-18 · img.chat.vercel
    // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
    yield* chatCases(
      "image/vercel-chat/" + name,
      vercel,
      chat(input, [], imagePairReply(true)),
      {
        dialect: "vercel",
      },
    );
  }
  // Sources checked 2026-12-18 · img.chat.vercel
  // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
  yield* chatCases(
    "image/vercel-chat/no-image",
    vercel,
    chat(basic, ["Please specify", " a color."]),
    {
      dialect: "vercel",
    },
  );
  // Sources checked 2026-12-18 · img.chat.vercel
  // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
  yield* chatCases(
    "image/vercel-chat/empty-images",
    vercel,
    chat(basic, ["Need", " more detail."], {
      message: { role: "assistant", content: "Need more detail.", images: [] },
      deltas: [{ content: "Need", images: [] }, { content: " more detail." }],
    }),
    { dialect: "vercel" },
  );
  const control = chat({ ...basic, modalities: ["image"] }, [], {
    message: { role: "assistant", content: null, images: [attachments[0]] },
    deltas: [{ images: [attachments[0]] }],
    gate: { control: "terminal-only" },
  });
  // Sources checked 2026-12-18 · img.chat.vercel
  // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
  yield* chatCases(
    "image/vercel-chat/single",
    vercel,
    control,
    { dialect: "vercel" },
    chatAPI,
    "One image and no other output permit only a framing check.",
  );
}

const direct = "openai/gpt-image-2";
const tag = "img.vercel";
const vercelTarget = (model: string) =>
  imageTarget(model, { dialect: "vercel" });
const generated = (bytes: string, meta: Obj = {}) =>
  json({ created, data: [{ b64_json: bytes }], ...meta });
function* vercel(): Plan {
  for (const provider of [
    direct,
    "bfl/flux-2-pro",
    "spacexai/grok-imagine-image",
  ]) {
    const body = { model: provider, prompt, n: 1, response_format: "b64_json" };
    const name = provider.replace("/", "-");
    // Sources checked 2026-12-18 · img.vercel
    // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
    yield single(
      "image/vercel/make-" + name,
      tag,
      vercelTarget(provider),
      same(request(generatePath, body), generated(first)),
    );
  }
  const bfl = "bfl/flux-2-pro";
  const options = {
    blackForestLabs: { outputFormat: "jpeg", safetyTolerance: 2 },
  };
  const x = {
    model: bfl,
    prompt,
    n: 1,
    response_format: "b64_json",
    providerOptions: options,
  };
  // Sources checked 2026-12-18 · img.vercel
  // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
  yield single(
    "image/vercel/provider-options",
    tag,
    vercelTarget(bfl),
    same(
      request(generatePath, x),
      generated(jpeg, {
        providerMetadata: {
          blackForestLabs: { requestId: "image_42", finishReason: "complete" },
          gateway: { routing: { resolvedProvider: "bfl" } },
        },
      }),
    ),
    "The providerMetadata payload is opaque. Its nested keys here are synthetic.",
  );
  // Sources checked 2026-12-18 · img.vercel
  // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
  yield single(
    "image/vercel/multiple",
    tag,
    vercelTarget(bfl),
    same(
      request(generatePath, {
        model: bfl,
        prompt,
        n: 3,
        providerOptions: { blackForestLabs: { outputFormat: "png" } },
      }),
      json({
        created,
        data: [first, second, png(78)].map((b64_json) => ({ b64_json })),
      }),
    ),
  );
  yield* vercelImageVercel();
}

function* vercelImageVercel(): Plan {
  const singleFile = [
    pixels(),
    ...fields({ model: direct, prompt: instruction }),
  ];
  const ordered = [
    ...fields({ model: direct, prompt: instruction }),
    pixels("image[]"),
    filePart("image[]", "photo.jpg", "image/jpeg", jpeg),
    attachment("image[]", png(31), "third.png"),
  ];
  for (const [shape, parts] of Object.entries({
    single: singleFile,
    many: ordered,
    masked: [...singleFile, attachment("mask", png("alpha"))],
  }))
    // Sources checked 2026-12-18 · img.vercel
    // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
    yield single(
      "image/vercel/" + shape,
      tag,
      vercelTarget(direct),
      same(
        request(editPath, undefined, { multipart: parts }),
        generated(png("edited")),
      ),
    );
  for (const provider of [
    direct,
    "bfl/flux-kontext-pro",
    "bfl/flux-pro-1.0-fill",
    "google/gemini-3.1-flash-image",
    "spacexai/grok-imagine-image",
  ]) {
    const images = provider === direct ? [url, reference] : [url];
    const q = { model: provider, prompt: instruction, images };
    // Sources checked 2026-12-18 · img.vercel
    // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
    yield single(
      "image/vercel/url-" + provider,
      tag,
      vercelTarget(provider),
      same(request(editPath, q), generated(first)),
    );
  }
  // Sources checked 2026-12-18 · img.vercel
  // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
  yield single(
    "image/vercel/file",
    tag,
    vercelTarget(direct),
    same(
      request(editPath, {
        model: direct,
        prompt: instruction,
        images: [sourceId],
      }),
      openaiError(
        "json",
        "File references are unavailable.",
        "images[0].file_id",
        "invalid_request",
      ),
    ),
  );
  for (const [label, input] of Object.entries({
    form: request(editPath, undefined, {
      multipart: [
        ...singleFile,
        fieldPart("stream", true),
        fieldPart("partial_images", 2),
      ],
    }),
    json: request(editPath, {
      model: direct,
      prompt: instruction,
      images: [reference],
      stream: true,
      partial_images: 1,
    }),
  }))
    // Sources checked 2026-12-18 · img.vercel.fallback
    // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
    yield single(
      "image/vercel/buffered-" + label,
      "img.vercel.fallback",
      vercelTarget(direct),
      same(input, generated(first)),
      "The edit endpoint returns JSON even when streaming is requested. This case cannot prove incremental delivery.",
    );
}

function* azure(): Plan {
  const tag = "img.azure";
  const deployment = "flag-painter";
  const api = "/openai/v1/images/generations?api-version=preview";
  const edit =
    "/openai/deployments/" +
    deployment +
    "/images/edits?api-version=2025-04-01";
  const destination = imageTarget(deployment);
  yield* azureDeployment(tag, deployment, destination);
  const options = { model: deployment, size: square, n: 1, quality: "high" };
  const controls = fields({ ...options, prompt: instruction });
  const formRequest =
    (parts: Upload[], n = 2): Wire =>
    (mode) => ({
      ...form([...controls, ...parts], n, edit)(mode),
      auth: "api-key",
    });
  const base = (mode: Mode, extra: Obj = {}) =>
    request(
      api,
      {
        ...options,
        prompt,
        ...extra,
        ...(mode === "sse" ? { stream: true, partial_images: 2 } : {}),
      },
      { auth: "api-key" },
    );
  const create: Wire = (mode) => base(mode);
  const jpg = filePart("image[]", "second.jpg", "image/jpeg", jpeg);
  const mask = attachment("mask", png("alpha"));
  const picture = pixels("image[]");
  const many = Array.from({ length: 16 }, (_, i) =>
    attachment("image[]", png(i + 1), "source" + i + ".png"),
  );
  for (const [label, op, wire] of [
    ["create", "generation", create],
    ["one", "edit", formRequest([picture])],
    ["photo", "edit", formRequest([jpg])],
    ["many", "edit", formRequest(many, 3)],
    ["mask", "edit", formRequest([picture, jpg, mask])],
  ] as [string, Operation, Wire][]) {
    // Sources checked 2026-12-18 · img.azure
    // https://learn.microsoft.com/en-us/azure/foundry/openai/how-to/dall-e
    yield* variants("image/azure/" + label, tag, both, destination, (mode) => {
      if (mode === "json")
        return same(
          wire(mode),
          generated(op === "edit" ? png("edited") : first),
        );
      return imagePair(mode, wire, op, { model: "gpt-image-2" });
    });
  }
  // Sources checked 2026-12-18 · img.azure
  // https://learn.microsoft.com/en-us/azure/foundry/openai/how-to/dall-e
  yield* variants("image/azure/alpha", tag, both, destination, (mode) =>
    imagePair(
      mode,
      (m) => base(m, { background: "transparent", output_format: "png" }),
      "generation",
      {
        background: "transparent",
        model: "gpt-image-2",
      },
    ),
  );
  for (const [label, wire] of Object.entries({
    input: formRequest([filePart("image[]", "x.webp", "image/webp", webp)]),
    over: formRequest([...many, picture]),
    output: (mode: Mode) => base(mode, { output_format: "webp" }),
    json: (mode: Mode) =>
      request(
        edit,
        {
          ...options,
          images: [reference],
          prompt: instruction,
          stream: mode === "sse",
        },
        { auth: "api-key" as const },
      ),
    format: (mode: Mode) => base(mode, { response_format: "b64_json" }),
  }))
    // Sources checked 2026-12-18 · img.azure
    // https://learn.microsoft.com/en-us/azure/foundry/openai/how-to/dall-e
    yield* variants(
      "image/azure/reject-" + label,
      tag,
      both,
      destination,
      (mode) =>
        same(
          wire(mode),
          json(
            {
              error: {
                code: "BadRequest",
                message: "Unsupported image input or format.",
              },
            },
            400,
            {
              "apim-request-id": "azure-f4",
            },
          ),
          mode === "sse" ? { control: "rejected" } : undefined,
        ),
    );
}

function* azureDeployment(
  tag: string,
  deployment: string,
  destination: Target,
): Plan {
  const deploy = "/openai/deployments/" + deployment + "/images/";
  const query = "?api-version=2025-04-01-preview";
  for (const operation of ["generation", "edit"] as const) {
    const wire: Wire = (mode) => {
      if (operation === "generation")
        return request(
          deploy + "generations" + query,
          {
            prompt,
            size: square,
            ...(mode === "sse" ? { stream: true, partial_images: 2 } : {}),
          },
          { auth: "api-key" },
        );
      return {
        ...form(
          [pixels(), fieldPart("prompt", instruction)],
          2,
          deploy + "edits" + query,
        )(mode),
        auth: "api-key",
      };
    };
    // Sources checked 2026-12-18 · img.azure
    // https://learn.microsoft.com/en-us/azure/foundry/openai/how-to/dall-e
    yield* variants(
      "image/azure/deployment-" + operation,
      tag,
      both,
      destination,
      (mode) => imagePair(mode, wire, operation, { model: "gpt-image-1.5" }),
    );
  }
}

export function* imageGateways(): Plan {
  yield* chatPictures();
  yield* vercel();
  yield* azure();
}
