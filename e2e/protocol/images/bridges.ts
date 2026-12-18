import {
  type Request,
  type Target,
  both,
  check,
  comment,
  data,
  done,
  googleModes,
  inspect,
  json,
  named,
  offer,
  request,
  responseModes,
  send,
  specimen,
  stream,
  type Obj,
} from "../contract";
import {
  dialogue,
  generationReply,
  generationRequest,
  responsesTarget,
  route,
  single,
  type Plan,
} from "../examples";
import { chat, chatAPI } from "../fixtures/chat";
import { gemini, geminiAPI } from "../fixtures/gemini";
import { b64, inline, png, pngURI } from "../fixtures/media";
import { astra, responsesAPI } from "../fixtures/responses";
import { text, visitor } from "../gemini/common";
import { identifier, matches, oneOf, optional, unixTime } from "../match";
import { user } from "../responses/common";
import { banana } from "./banana";
import {
  created,
  generatePath,
  heldMedia,
  imageTarget,
  instruction,
  mask,
  prompt,
  reference,
  square,
  sun,
} from "./common";
import { gpt, prediction, runPrediction } from "./replicate";
import { preview, ref, routerRequest, routerTarget } from "./router";
import {
  routeTag,
  previewGate,
  routerModel,
  basic,
  shape,
  imagesRequest,
  pricing,
  routerReply,
  detail,
  bridge,
  imageOutput,
  output,
  draft,
  later,
  hostedBody,
  toolOutput,
  raw,
  artifact2,
  artifact,
  locations,
  pollPath,
  file,
  external,
  goal,
} from "./bridge-common";
import { controls, masked, incompatible } from "./bridge-controls";

function* direct(): Plan {
  for (const op of ["generation", "edit"] as const) {
    const edit = op === "edit";
    const tags = routeTag(op) + " img.cross.raster";
    for (const mode of both) {
      const observation = mode === "sse" ? previewGate : undefined;
      const { images, router, bill, routerOutput, detailWithBreakdown } =
        directImagesSetup(op, edit, mode);
      // Sources checked 2026-12-18 · img.cross.raster img.cross.create img.cross.edit
      // https://developers.openai.com/api/reference/resources/images/methods/generate
      // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
      // https://developers.openai.com/api/reference/resources/images/methods/edit
      yield dialogue(
        bridge + "router-to-images/" + op + "/" + mode,
        tags,
        mode,
        imageTarget(sun, { models: { [routerModel]: sun } }),
        [
          {
            client: router,
            upstream: images,
            offered: imageOutput(mode, op, sun, true, detail(edit)),
            expected: routerOutput,
            observation,
          },
        ],
        "The selected OpenAI stream uses two previews. Do not add a Chat terminator to Images.",
      );
      const routerOrigin = {
        ...routerTarget(routerModel),
        models: { [sun]: routerModel },
      };
      if (edit && mode === "json") {
        // Sources checked 2026-12-18 · img.cross.controls
        // https://developers.openai.com/api/reference/resources/images/methods/generate
        // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
        // https://developers.openai.com/api/reference/resources/images/methods/edit
        yield single(
          bridge + "router-unknown-split",
          "img.cross.controls",
          routerOrigin,
          {
            client: images,
            upstream: router,
            offered: routerOutput,
            expected: imageOutput("json", op, sun, false),
          },
          "Only a total is available. Omit the optional structured usage instead of inventing the split.",
        );
      }
      if (mode === "sse") {
        yield* directPreviewCases(
          op,
          images,
          router,
          routerOrigin,
          detailWithBreakdown,
        );
      }
      for (const upload of edit ? [false, true] : [false]) {
        const client = upload ? imagesRequest(mode, op, sun, {}, true) : images;
        const usage = {
          input_tokens: bill.prompt_tokens,
          output_tokens: bill.completion_tokens,
          total_tokens: bill.total_tokens,
          input_tokens_details: detail(edit).input_tokens_details,
        };
        // Sources checked 2026-12-18 · img.cross.raster img.cross.create img.cross.edit
        // https://developers.openai.com/api/reference/resources/images/methods/generate
        // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
        // https://developers.openai.com/api/reference/resources/images/methods/edit
        yield dialogue(
          bridge + "images-to-router/" + op + (upload ? "-form/" : "/") + mode,
          tags,
          mode,
          { ...routerTarget(routerModel), models: { [sun]: routerModel } },
          [
            {
              client,
              upstream: router,
              offered: routerReply(mode, op, detailWithBreakdown),
              expected: imageOutput(mode, op, sun, false, usage),
              observation,
            },
          ],
          "This provider extension supplies text and image token counts. Request stream without the OpenAI-only partial_images control.",
        );
      }
    }
  }
}
function* directPreviewCases(
  op: "edit" | "generation",
  images: Request,
  router: Request,
  routerOrigin: Target,
  detailWithBreakdown: Obj,
): Plan {
  const mode = "sse";
  const edit = op === "edit";
  const final = data({
    type: "image_generation.completed",
    created: created + 2,
    b64_json: output(op),
    media_type: "image/png",
    usage: detailWithBreakdown,
  });
  const translated = imageOutput(mode, op, sun, false, detail(edit));
  // Sources checked 2026-12-18 · img.cross.errors
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  // https://developers.openai.com/api/reference/resources/images/methods/generate
  yield dialogue(
    bridge + "no-preview/" + op,
    "img.cross.errors",
    "sse",
    routerOrigin,
    [
      {
        client: images,
        upstream: router,
        offered: stream("sse", [comment(""), comment(""), final, done]),
        expected: stream("sse", [translated.feed!.frames.at(-1)!]),
        observation: { control: "terminal-only" },
      },
    ],
    "This origin sends only comments before the final raster. Do not synthesize previews or infer early delivery.",
  );
  const error = {
    type: "error",
    error: {
      message: "Render failed.",
      type: "server_error",
      code: "server_error",
      param: null,
    },
  };
  // Sources checked 2026-12-18 · img.cross.errors live.failure
  // https://openrouter.ai/docs/guides/overview/multimodal/image-generation
  // https://developers.openai.com/api/reference/resources/images/methods/generate
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield dialogue(
    bridge + "preview-error/" + op,
    "img.cross.errors live.failure",
    "sse",
    routerOrigin,
    [
      {
        client: images,
        upstream: router,
        offered: stream("sse", [
          preview(draft, 0),
          comment(""),
          preview(later, 1),
          data(error),
          done,
        ]),
        expected: stream("sse", [
          ...translated.feed!.frames.slice(0, 2),
          named(error),
        ]),
        observation: previewGate,
      },
    ],
    "Stop on a provider error. No preview may become the final image.",
  );
}

function directImagesSetup(
  op: "edit" | "generation",
  edit: boolean,
  mode: "json" | "sse",
) {
  const options = {
    model: routerModel,
    prompt: basic(op),
    ...shape,
    ...(edit
      ? {
          input_references: [ref(reference.image_url), ref(pngURI(png(11)))],
        }
      : {}),
  };
  const images = imagesRequest(mode, op, sun);
  const router = routerRequest(mode, options);
  const bill = pricing(edit);
  const routerOutput = routerReply(mode, op, bill);
  const detailWithBreakdown = {
    ...bill,
    completion_tokens_details: { image_tokens: 1120, reasoning_tokens: 0 },
    prompt_tokens_details: detail(edit).input_tokens_details,
  };
  return { images, router, bill, routerOutput, detailWithBreakdown };
}

function* hostedBridges(): Plan {
  for (const responseMode of responseModes)
    for (const [op, masked] of [
      ["generation", false],
      ["edit", false],
      ["edit", true],
    ] as const) {
      const imageMode = responseMode === "ws" ? "sse" : responseMode;
      const body = hostedBody(responseMode, op, masked);
      const tool = generationRequest(responseMode, responsesAPI, { body });
      const image = imagesRequest(imageMode, op, sun, masked ? { mask } : {});
      const qualifier = op + (masked ? "-mask/" : "/") + responseMode;
      const observation = responseMode === "json" ? undefined : previewGate;
      const tags = "img.cross.hosted";
      const bill = detail(op === "edit");
      const imageResult = imageOutput(imageMode, op, sun, true, bill);
      // Sources checked 2026-12-18 · img.cross.hosted
      // https://developers.openai.com/api/docs/guides/tools-image-generation
      // https://developers.openai.com/api/reference/resources/images/methods/generate
      yield dialogue(
        bridge + "tool-to-images/" + qualifier,
        tags,
        responseMode,
        imageTarget(sun, { models: { [astra]: sun } }),
        [
          {
            client: tool,
            upstream: image,
            offered: imageResult,
            expected: toolOutput(responseMode, body, op, false),
            observation,
          },
        ],
        "The direct provider has no outer language-model usage. Keep the image usage under tool_usage.",
      );
      const destination = responsesTarget(astra, responseMode, {
        transport: responseMode === "ws" ? "prefer_ws" : "http",
      });
      const downstream = imageOutput(imageMode, op, sun, false, bill);
      if (imageMode === "sse")
        downstream.feed!.frames.at(-1)!.data = {
          ...(downstream.feed!.frames.at(-1)!.data as Obj),
          created_at: unixTime("done-at"),
        };
      // Sources checked 2026-12-18 · img.cross.hosted
      // https://developers.openai.com/api/docs/guides/tools-image-generation
      // https://developers.openai.com/api/reference/resources/images/methods/generate
      yield dialogue(
        bridge + "images-to-tool/" + qualifier,
        tags,
        imageMode,
        { ...destination, models: { [sun]: astra } },
        [
          {
            client: image,
            upstream: tool,
            offered: toolOutput(responseMode, body, op, true),
            expected: downstream,
            observation,
          },
        ],
        "The forced image call returns image-specific usage. Do not charge outer reasoning as image tokens.",
      );
    }
}

function* mixed(): Plan {
  for (const op of ["generation", "edit"] as const)
    for (const mode of googleModes) {
      const chatMode = mode === "array" ? "sse" : mode;
      const { chatModel, client, google, proof, chatMessage, googleOutput } =
        mixedChatModelSetup(op);
      const inputChat = generationRequest(chatMode, chatAPI, chatMessage);
      const inputGoogle = generationRequest(mode, geminiAPI, { body: google });
      const observation = mode === "json" ? undefined : proof;
      const accept =
        mode === "array" ? "application/json" : "text/event-stream";
      const transport = op + "/" + mode;
      const tag = "img.cross.mixed";
      const chatDown = {
        ...chatMessage,
        result: { ...chatMessage.result, created: unixTime("generated-chat") },
        events: chatMessage.events.map((e) => ({
          ...e,
          created: unixTime("generated-chat"),
        })),
      };
      // Sources checked 2026-12-18 · img.cross.mixed
      // https://aistudio.google.com/docs/image-generation?generate-content=true
      // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
      // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/image-generation
      yield dialogue(
        bridge + "chat-to-google/" + transport,
        tag,
        chatMode,
        route("gemini", banana, {
          models: { [chatModel]: banana },
          ...(mode === "json" ? {} : { headers: { accept } }),
        }),
        [
          {
            client: inputChat,
            upstream:
              mode === "json"
                ? inputGoogle
                : { ...inputGoogle, headers: { accept } },
            offered: generationReply(mode, geminiAPI, googleOutput(true)),
            expected: generationReply(chatMode, chatAPI, chatDown),
            observation,
          },
        ],
        "No signature slots exist in this Chat profile. Preserve the images separately from text.",
      );
      const vercelChat = {
        ...chatMessage,
        body: {
          model: chatModel,
          messages: client.messages,
          modalities: client.modalities,
        },
      };
      const plainGoogle = generationRequest(mode, geminiAPI, {
        body: {
          ...google,
          generationConfig: { responseModalities: ["TEXT", "IMAGE"] },
        },
      });
      // Sources checked 2026-12-18 · img.cross.mixed
      // https://aistudio.google.com/docs/image-generation?generate-content=true
      // https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
      // https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-chat-completions/image-generation
      yield dialogue(
        bridge + "google-to-chat/" + transport,
        tag,
        mode,
        route("chat_completion", chatModel, {
          dialect: "vercel",
          models: { [banana]: chatModel },
        }),
        [
          {
            client: plainGoogle,
            upstream: generationRequest(chatMode, chatAPI, vercelChat),
            offered: generationReply(chatMode, chatAPI, vercelChat),
            expected: generationReply(mode, geminiAPI, googleOutput(false)),
            observation,
          },
        ],
        "Do not invent opaque Google thought signatures when converting an unsigned Chat response.",
      );
    }
}

function mixedChatModelSetup(op: "edit" | "generation") {
  const chatModel = "google/" + banana;
  const entries =
    op === "edit"
      ? [
          ref(reference.image_url),
          { type: "text", text: instruction },
          ref(pngURI(png(11))),
        ]
      : [{ type: "text", text: prompt }];
  const content =
    op === "edit"
      ? [
          inline("image/png", raw),
          text(instruction),
          inline("image/png", png(11)),
        ]
      : [text(prompt)];
  const client = {
    model: chatModel,
    messages: [user(entries)],
    modalities: ["text", "image"],
    image_config: { aspect_ratio: "1:1", image_size: "1K" },
  };
  const google = {
    model: banana,
    contents: [visitor(...content)],
    generationConfig: {
      responseModalities: ["TEXT", "IMAGE"],
      imageConfig: { aspectRatio: "1:1", imageSize: "1K" },
    },
  };
  const a = png(28),
    b = png(29);
  const proof = heldMedia(a, b);
  const files = [ref(pngURI(a)), ref(pngURI(b))];
  const chatMessage = chat(client, [], {
    id: "response-picture-4",
    message: { role: "assistant", content: "Variants.", images: files },
    deltas: [
      { content: "Variants." },
      { images: [files[0]] },
      { images: [files[1]] },
    ],
    gate: proof,
    usage: {
      prompt_tokens: 37,
      completion_tokens: 2244,
      total_tokens: 2281,
      completion_tokens_details: { image_tokens: 2240 },
    },
  });
  const outputParts = [
    text("Variants."),
    inline("image/png", a),
    inline("image/png", b),
  ];
  const metadata = {
    promptTokenCount: 37,
    candidatesTokenCount: 2244,
    totalTokenCount: 2281,
    candidatesTokensDetails: [
      { modality: "TEXT", tokenCount: 4 },
      { modality: "IMAGE", tokenCount: 2240 },
    ],
  };
  const googleOutput = (signed: boolean) => {
    const parts = outputParts.map((part, n) =>
      signed ? { ...part, thoughtSignature: b64("google-only-" + n) } : part,
    );
    return gemini(
      google,
      parts,
      parts.map((p) => [p]),
      proof,
      { id: "response-picture-4", usage: metadata },
    );
  };
  return { chatModel, client, google, proof, chatMessage, googleOutput };
}

function* predictions(): Plan {
  const tags = "img.cross.replicate img.cross.poll";
  for (const op of ["generation", "edit"] as const) {
    const { input, client, upstream, origin, ready, rendering } =
      predictionsInputSetup(op);
    const expected = json({
      created: unixTime("translated"),
      model: "gpt-image-2",
      output_format: "png",
      data: [{ b64_json: png(12) }, { b64_json: png(33) }],
    });
    for (const wait of [true, false]) {
      const head = json(wait ? rendering : ready, wait ? 202 : 201, {
        location: locations.get,
      });
      // Sources checked 2026-12-18 · img.cross.replicate img.cross.poll
      // https://replicate.com/docs/topics/predictions/create-a-prediction
      // https://aistudio.google.com/docs/image-generation?generate-content=true
      // https://docs.grok.com/developers/rest-api-reference/inference/images
      yield specimen(
        bridge + "prediction-" + op + "-" + wait,
        tags,
        "json",
        origin,
        [
          send("initial", client),
          inspect("initial", upstream),
          offer("initial", head),
          ...(wait
            ? [
                inspect(
                  "poll",
                  request(pollPath, undefined, { method: "GET" }),
                  "initial",
                ),
                offer("poll", json(ready)),
              ]
            : []),
          inspect("second", file(artifact2), wait ? "poll" : "initial"),
          offer("second", external(png(12))),
          inspect("first", file(artifact), wait ? "poll" : "initial"),
          offer("first", external(png(33))),
          check("initial", expected),
        ],
        "This fixture uses a serial downloader and no external storage. Keep the provider's array order. A URL cannot replace requested bytes.",
      );
    }
    const failure = {
      error: {
        message: matches(
          "[Ff]ail|[Rr]ender|[Pp]rediction|[Dd]ownload|[Ff]ile|[Ii]mage",
        ),
        type: matches(".+"),
        param: optional(null),
        code: optional(oneOf(null, matches(".+"))),
      },
    };
    // Sources checked 2026-12-18 · img.cross.replicate img.cross.poll
    // https://replicate.com/docs/topics/predictions/create-a-prediction
    // https://aistudio.google.com/docs/image-generation?generate-content=true
    // https://docs.grok.com/developers/rest-api-reference/inference/images
    yield specimen(
      bridge + "prediction-late-failure-" + op,
      tags,
      "json",
      origin,
      [
        send("initial", client),
        inspect("initial", upstream),
        offer("initial", json(ready, 201)),
        inspect("available", file(artifact2), "initial"),
        offer("available", external(png(12))),
        inspect("missing", file(artifact), "initial"),
        offer("missing", json({ detail: "Artifact unavailable." }, 404)),
        check("initial", { status: 502, body: failure }),
      ],
      "One artifact was available. Do not report a partial image list as success.",
    );
    for (const missing of [false, true]) {
      const failed = prediction(gpt, input, "failed", null, {
        urls: locations,
        error: "Render failed.",
      });
      // Sources checked 2026-12-18 · img.cross.replicate img.cross.poll
      // https://replicate.com/docs/topics/predictions/create-a-prediction
      // https://aistudio.google.com/docs/image-generation?generate-content=true
      // https://docs.grok.com/developers/rest-api-reference/inference/images
      yield specimen(
        bridge + "prediction-error-" + op + "-" + missing,
        tags,
        "json",
        origin,
        [
          send("initial", client),
          inspect("initial", upstream),
          offer("initial", json(missing ? ready : failed, 201)),
          ...(missing
            ? [
                inspect("download", file(artifact2), "initial"),
                offer("download", json({ detail: "File unavailable." }, 404)),
              ]
            : []),
          check("initial", { status: 502, body: failure }),
        ],
        "The translation profile uses a gateway error for a failed prediction or missing artifact. Do not return a partial success.",
      );
    }
  }
  yield* predictionsPredictionGoogle(tags);
}

function predictionsInputSetup(op: "generation" | "edit") {
  const isEdit = op === "edit";
  const description = basic(op);
  const input = {
    prompt: description,
    number_of_images: 2,
    aspect_ratio: square,
    output_format: "png",
    quality: "high",
    background: "opaque",
    ...(isEdit ? { input_images: [reference.image_url, pngURI(png(11))] } : {}),
  };
  const client = imagesRequest("json", op, "gpt-image-2", { n: 2 });
  const upstream = runPrediction(gpt, input);
  const origin = route("replicate", gpt, { models: { "gpt-image-2": gpt } });
  const files = [artifact2, artifact];
  const ready = prediction(gpt, input, "succeeded", files, {
    urls: locations,
  });
  const rendering = prediction(gpt, input, "processing", null, {
    urls: locations,
  });
  return { input, client, upstream, origin, ready, rendering };
}

function* predictionsPredictionGoogle(tags: string): Plan {
  const model = "google/nano-banana-3";
  const q = {
    prompt: instruction,
    image_input: [pngURI(raw)],
    output_format: "png",
    aspect_ratio: "match_input_image",
  };
  const google = request(
    "/v1beta/models/" + banana + ":generateContent",
    {
      contents: [visitor(inline("image/png", raw), text(instruction))],
      generationConfig: {
        responseModalities: ["IMAGE"],
        responseFormat: { image: { mimeType: "IMAGE_PNG" } },
      },
    },
    { auth: "x-goog-api-key" },
  );
  // Sources checked 2026-12-18 · img.cross.replicate img.cross.poll
  // https://replicate.com/docs/topics/predictions/create-a-prediction
  // https://aistudio.google.com/docs/image-generation?generate-content=true
  // https://docs.grok.com/developers/rest-api-reference/inference/images
  yield specimen(
    bridge + "prediction-google",
    tags,
    "json",
    route("replicate", model, { models: { [banana]: model } }),
    [
      send("edit", google),
      inspect("edit", runPrediction(model, q)),
      offer(
        "edit",
        json(
          prediction(model, q, "succeeded", artifact, { urls: locations }),
          201,
        ),
      ),
      inspect("bytes", file(artifact), "edit"),
      offer("bytes", external(goal)),
      check(
        "edit",
        json({
          modelVersion: banana,
          responseId: identifier("google-result"),
          candidates: [
            {
              index: 0,
              finishReason: "STOP",
              content: { parts: [inline("image/png", goal)], role: "model" },
            },
          ],
        }),
      ),
    ],
    "This provider returns one URI instead of an array. Do not invent a thought signature.",
  );
  yield* predictionsGrokDeferred();
}

function* predictionsGrokDeferred(): Plan {
  const grok = "grok-imagine-image-2.0";
  const alias = "x-ai/" + grok;
  const output = { model: alias, prompt, n: 1, response_format: "b64_json" };
  const input = {
    model: grok,
    prompt,
    n: 1,
    response_format: "url",
    deferred: true,
  };
  const get = request("/deferred/v1/images/picture-id", undefined, {
    method: "GET",
  });
  // Sources checked 2026-12-18 · img.cross.poll
  // https://replicate.com/docs/topics/predictions/create-a-prediction
  // https://docs.grok.com/developers/rest-api-reference/inference/images
  yield specimen(
    bridge + "grok-deferred",
    "img.cross.poll",
    "json",
    imageTarget(grok, { models: { [alias]: grok }, base: "/deferred" }),
    [
      send("draw", routerRequest("json", output)),
      inspect("draw", request("/deferred" + generatePath, input)),
      offer("draw", json({ request_id: "picture-id" })),
      inspect("poll1", get, "draw"),
      offer(
        "poll1",
        json({ request_id: "picture-id", status: "pending" }, 202),
      ),
      inspect("poll2", get, "poll1"),
      offer(
        "poll2",
        json({
          request_id: "picture-id",
          status: "done",
          data: [{ url: artifact, mime_type: "image/png" }],
        }),
      ),
      inspect("fetch", file(artifact), "poll2"),
      offer("fetch", external(goal)),
      check(
        "draw",
        json({
          created: unixTime(),
          data: [{ b64_json: goal, media_type: "image/png" }],
        }),
      ),
    ],
    "The /deferred fixture mount accepts only asynchronous Grok requests. The client uses the Router image interface. No polling interval or live delivery is inferred.",
  );
}

export function* imageBridges(): Plan {
  yield* controls();
  yield* direct();
  yield* mixed();
  yield* hostedBridges();
  yield* masked();
  yield* predictions();
  yield* incompatible();
}
