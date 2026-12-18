import { both, live, signal, type Obj } from "../contract";
import {
  type Generation,
  type Plan,
  generationFrames,
  nativeGeneration,
  responsesTarget,
  variants,
} from "../examples";
import {
  jpeg,
  jpegDraft,
  png,
  pngURI,
  webp,
  webpDraft,
} from "../fixtures/media";
import {
  astra,
  item,
  outputMessage,
  responseInput,
  responses,
  responsesAPI,
  type Item,
} from "../fixtures/responses";
import { badResponse } from "../fixtures/failure";
import {
  incremental,
  sample,
  sequence,
  text,
  timed,
  user,
} from "../responses/common";
import { toolUsage } from "../responses/search";
import {
  animation,
  author,
  flare,
  gif,
  hosted,
  instruction,
  markupXML,
  mask,
  outputDetails,
  prompt,
  quick,
  spending,
  square,
  summer,
  sun,
  svgUsage,
  vectorPrompt,
} from "./common";

const type = "image_generation_call";
const tool = { type: "image_generation" };
const choice = { tool_choice: tool };
const cap = "img.response.tool";
const result = "img.response.output";
const stages = "img.response.stream";
const editTag = "img.response.edit";
const special = "img.response.special";
const first = png(24);
const next = png(25);
const final = png(26);
const shape = {
  size: square,
  quality: "high",
  output_format: "png",
  background: "opaque",
};
const body = (config: Obj = {}, input: unknown = prompt, extra: Obj = {}) =>
  responseInput(
    input,
    { tools: [{ ...tool, model: sun, ...config }], ...choice, ...extra },
    astra,
  );
const uploaded = {
  type: "input_image",
  file_id: "file-image012",
  detail: "high",
};
const inline = {
  type: "input_image",
  image_url: pngURI(png(1)),
  detail: "auto",
};
const history = [
  user([
    text(instruction),
    inline,
    { type: "input_image", image_url: hosted, detail: "low" },
    uploaded,
  ]),
];
const editing = (config: Obj) => body({ action: "edit", ...config }, history);
const imageCost = (edit: boolean) => ({
  ...spending(edit ? "edit" : "generation"),
  cached_tokens: edit ? 15 : 5,
  cached_tokens_details: {
    cached_image_tokens: edit ? 10 : 0,
    cached_text_tokens: 5,
  },
  output_tokens_details: outputDetails(),
});
const bill = (edit = false) => ({ tool_usage: toolUsage(0, imageCost(edit)) });
const intro = outputMessage(["A harbor", " flag."], "msg_flag_before");
const caption = outputMessage(["Blue", " panel."], "msg_flag_after");
const textGate = live("Blue", "panel");

export function imageItem(
  id: unknown,
  result: string | null,
  previews: string[],
  attributes: Obj = {},
  options: Obj = {},
): Item {
  const event = (kind: string, extra: Obj = {}) => ({
    type: "response.image_generation_call." + kind,
    item_id: id,
    ...extra,
  });
  const added = { type, id, status: "in_progress", result: null };
  const full = {
    type,
    id,
    status: result === null ? "failed" : "completed",
    result,
    ...attributes,
  };
  return item(full, added, [
    event("in_progress"),
    event("generating"),
    ...previews.map((partial_image_b64, partial_image_index) =>
      event("partial_image", {
        partial_image_b64,
        partial_image_index,
        ...options,
      }),
    ),
    ...(result === null ? [] : [event("completed")]),
  ]);
}

export function hostedPicture(
  input: Obj,
  id: string,
  picture: string,
  previews: string[],
  attributes: Obj = shape,
  edit = false,
  complete: Obj = bill(edit),
): Generation {
  const details = {
    ...attributes,
    action: edit ? "edit" : "generate",
    revised_prompt: edit ? instruction : prompt,
  };
  const image = imageItem("ig_" + id, picture, previews, details, attributes);
  const gate = previews.length
    ? live(
        { ...signal(previews[0], "media", 0), item: "ig_" + id },
        signal(previews[1] ?? picture, "media", 0),
      )
    : textGate;
  return responses(input, previews.length ? [image] : [image, caption], gate, {
    id: "resp_" + id,
    complete,
    fragment: true,
    common: { previous_response_id: input.previous_response_id ?? null },
  });
}

function* drawings(): Plan {
  for (const model of [
    sun,
    flare,
    summer,
    quick,
    summer + "-2026-09-08",
    quick + "-2026-09-08",
    "gpt-image-2",
  ]) {
    for (const action of ["auto", "generate", "edit"]) {
      const edit = action === "edit";
      const q = body(
        { model, action, partial_images: 2, moderation: "auto", ...shape },
        edit ? history : prompt,
      );
      // Sources checked 2026-12-18 · img.response.tool img.response.output
      // https://developers.openai.com/api/docs/guides/tools-image-generation
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      // https://developers.openai.com/api/reference/resources/responses/streaming-events
      yield* sample(
        "images/hosted/" + model + "-" + action,
        cap + " " + result,
        hostedPicture(
          q,
          "action",
          edit ? png("edited") : final,
          [first, next],
          shape,
          edit,
        ),
      );
    }
  }
  const defaultTool = responseInput(prompt, { tools: [tool] }, astra);
  // Sources checked 2026-12-18 · img.response.tool
  // https://developers.openai.com/api/docs/guides/tools-image-generation
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  yield* sample(
    "images/hosted/implicit",
    cap,
    hostedPicture(defaultTool, "implicit", final, [], shape, false, {}),
  );
  for (const format of ["jpeg", "webp"] as const)
    for (const output_compression of [0, 100]) {
      const result = format === "jpeg" ? jpeg : webp;
      const preview = format === "jpeg" ? jpegDraft : webpDraft;
      const opt = { ...shape, output_format: format, quality: "max" };
      const q = body(
        {
          ...opt,
          output_compression,
          model: flare,
          complexity: "low",
          moderation: "low",
          partial_images: 1,
        },
        prompt,
        { reasoning: { effort: "high" } },
      );
      // Sources checked 2026-12-18 · img.response.tool
      // https://developers.openai.com/api/docs/guides/tools-image-generation
      // https://developers.openai.com/api/reference/resources/responses/methods/create
      yield* sample(
        "images/hosted/" + format + "-" + output_compression,
        cap,
        hostedPicture(q, "compressed", result, [preview], opt),
      );
    }
  const transparent = {
    ...shape,
    size: "1536x864",
    background: "transparent",
    quality: "xhigh",
  };
  // Sources checked 2026-12-18 · img.response.tool img.response.output
  // https://developers.openai.com/api/docs/guides/tools-image-generation
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* sample(
    "images/hosted/alpha",
    cap + " " + result,
    hostedPicture(
      body({
        ...transparent,
        partial_images: 1,
        complexity: "high",
      }),
      "alpha",
      png("layer", 1536, 864),
      [png("markup", 1536, 864)],
      transparent,
    ),
  );
  const mixed = imageItem("ig_middle", final, [first, next], {
    ...shape,
    action: "generate",
    revised_prompt: "Make two blue panels.",
  });
  // Sources checked 2026-12-18 · img.response.output
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* sample(
    "images/hosted/mixed",
    result,
    responses(
      body({ partial_images: 2 }),
      [intro, mixed, caption],
      live(signal(first, "media", 1), signal(next, "media", 1)),
      { complete: bill() },
    ),
  );
  yield* drawingsHostedNullable();
}

function* drawingsHostedNullable(): Plan {
  const optional = imageItem("ig_nullable", final, [], {
    action: null,
    revised_prompt: null,
    quality: null,
    size: null,
    output_format: null,
    background: null,
  });
  // Sources checked 2026-12-18 · img.response.output
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* sample(
    "images/hosted/nullable",
    result,
    responses(body(), [optional, caption], textGate),
  );
  const idle = responseInput(
    "Only describe the design.",
    { tools: [{ ...tool, model: sun }] },
    astra,
  );
  // Sources checked 2026-12-18 · img.response.output
  // https://developers.openai.com/api/reference/resources/responses/methods/create
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* sample(
    "images/hosted/no-call",
    result,
    responses(idle, [caption], textGate, {
      complete: { tool_usage: toolUsage(0) },
    }),
  );
  for (const [n, delivered] of [
    [0, 0],
    [1, 1],
    [2, 2],
    [3, 3],
    [3, 1],
    [2, 0],
  ]) {
    const previews = [first, next, png(27)].slice(0, delivered);
    // Sources checked 2026-12-18 · img.response.stream
    // https://developers.openai.com/api/reference/resources/responses/streaming-events
    yield* incremental(
      "images/hosted/count-" + n + "-" + delivered,
      stages,
      hostedPicture(body({ partial_images: n }), "renders", final, previews),
      delivered
        ? undefined
        : "The complete item precedes a separate text caption. The provider sends no partial preview.",
    );
  }
  const one = imageItem("ig_one", png(1), [first], {
    ...shape,
    action: "generate",
  });
  const two = imageItem("ig_two", png(2), [next], {
    ...shape,
    action: "generate",
  });
  // Sources checked 2026-12-18 · img.response.stream
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental(
    "images/hosted/multiple",
    stages,
    responses(
      body({ partial_images: 1 }, "Make two separate images."),
      [one, two],
      live(
        { ...signal(first, "media", 0), item: "ig_one" },
        signal(next, "media", 1),
      ),
    ),
  );
  const nonIncremental = responses(
    body({ partial_images: 0 }),
    [imageItem("ig_only", final, [], shape)],
    {
      control: "terminal-only",
    },
  );
  // Sources checked 2026-12-18 · img.response.stream
  // https://developers.openai.com/api/reference/resources/responses/streaming-events
  yield* incremental(
    "images/hosted/final-only",
    stages,
    nonIncremental,
    "Progress and one complete item are a framing control. No additional model output remains.",
  );
}

function* followups(): Plan {
  for (const [kind, input_image_mask] of Object.entries({
    inline: mask,
    file: { file_id: "file-mask" },
  })) {
    const query = editing({
      partial_images: 2,
      input_image_mask,
      model: summer,
    });
    // Sources checked 2026-12-18 · img.response.tool img.response.edit
    // https://developers.openai.com/api/docs/guides/tools-image-generation
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "images/mask-" + kind,
      cap + " " + editTag,
      hostedPicture(query, "mask", png("edited"), [first, next], shape, true),
    );
  }
  for (const input_fidelity of ["low", "high", null]) {
    // Sources checked 2026-12-18 · img.response.edit
    // https://developers.openai.com/api/docs/guides/tools-image-generation
    yield* sample(
      "images/legacy-" + input_fidelity,
      editTag,
      hostedPicture(
        editing({
          model: "gpt-image-1.5",
          input_fidelity,
          partial_images: 1,
        }),
        "legacy",
        final,
        [first],
        shape,
        true,
      ),
      responsesAPI,
      "Historical input fidelity profile.",
    );
  }
  yield* followupsWithSource();
}

function* followupsWithSource(): Plan {
  const tracking = { safety_identifier: "sample-ferry-user" };
  // Sources checked 2026-12-18 · img.response.edit
  // https://developers.openai.com/api/docs/guides/tools-image-generation
  yield* sample(
    "images/auto-with-source",
    editTag,
    hostedPicture(
      body({ action: "auto", partial_images: 1 }, history, tracking),
      "auto_edit",
      png("edited"),
      [first],
      shape,
      true,
    ),
  );
  const original = body({ partial_images: 2 }, prompt, {
    store: true,
    ...tracking,
  });
  const initial = hostedPicture(original, "reference", png(1), [first, next]);
  const edit = { partial_images: 1, action: "edit" };
  const second = (q: Obj) =>
    hostedPicture(q, "adjusted", png("edited"), [png(9)], shape, true);
  // Sources checked 2026-12-18 · img.response.edit
  // https://developers.openai.com/api/docs/guides/tools-image-generation
  yield* sequence("images/previous-response", editTag, [
    initial,
    second(
      body(edit, instruction, {
        ...tracking,
        store: true,
        previous_response_id: "resp_reference",
      }),
    ),
  ]);
  // Sources checked 2026-12-18 · img.response.edit
  // https://developers.openai.com/api/docs/guides/tools-image-generation
  yield* sequence("images/item-id", editTag, [
    initial,
    second(
      body(
        edit,
        [
          user([text(instruction)]),
          { type: "item_reference", id: "ig_reference" },
        ],
        tracking,
      ),
    ),
  ]);
  const replay = [
    user(prompt),
    ...(initial.result.output as Obj[]),
    user([text(instruction)]),
  ];
  // Sources checked 2026-12-18 · img.response.edit
  // https://developers.openai.com/api/docs/guides/tools-image-generation
  yield* sample(
    "images/stateless",
    editTag,
    second(body(edit, replay, { store: false })),
  );
  const originalItem = imageItem("ig_last", png(1), [], {
    action: "generate",
    revised_prompt: prompt,
    ...shape,
  });
  // Sources checked 2026-12-18 · img.response.edit
  // https://developers.openai.com/api/docs/guides/tools-image-generation
  yield* sample(
    "images/replay-with-file",
    editTag,
    second(
      body(
        edit,
        [
          user(prompt),
          originalItem.full,
          user([
            text("Use this as a color reference."),
            uploaded,
            text(instruction),
          ]),
        ],
        { store: false },
      ),
    ),
  );
}

function* formats(): Plan {
  for (const [name, settings] of Object.entries({
    default: {},
    implicit: { svg: { reasoning: { effort: "medium" } } },
    explicit: { svg: { model: author, reasoning: { effort: "high" } } },
  })) {
    const q = body(
      { quality: "low", complexity: "high", output_format: "svg", ...settings },
      vectorPrompt,
      {
        reasoning: { effort: "medium" },
      },
    );
    const svg = imageItem("ig_vector", markupXML, [], {
      action: "generate",
      output_format: "svg",
      revised_prompt: vectorPrompt,
      quality: "low",
      svg_usage: svgUsage,
    });
    // Sources checked 2026-12-18 · img.response.special
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "images/svg-" + name,
      special,
      responses(q, [svg, caption], textGate, { complete: bill() }),
      responsesAPI,
      "Selection is project-specific. The outer model continues with a caption after delivering a single SVG.",
    );
  }
  for (const [frame_count, frame_duration_ms, delay] of [
    [2, 123, 12],
    [16, 2000, 200],
  ] as const) {
    const q = body(
      {
        model: flare,
        output_format: "gif",
        frame_count,
        frame_duration_ms,
        partial_images: 0,
      },
      animation,
    );
    const result = gif(frame_count, delay);
    // Sources checked 2026-12-18 · img.response.special
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "images/gif-" + frame_count,
      special,
      hostedPicture(q, "gif", result, [], { ...shape, output_format: "gif" }),
    );
  }
  for (const moderation_stage of ["input", "output", "unknown"]) {
    const failed = imageItem("ig_failure", null, [], {
      action: "generate",
      revised_prompt: null,
      error: {
        code: "moderation_blocked",
        message: "The provider declined this image.",
        type: "image_generation_user_error",
        param: null,
        moderation_details: {
          categories: ["harassment", "violence"],
          moderation_stage,
        },
      },
    });
    const report = outputMessage(["Unable to generate", " this image."]);
    // Sources checked 2026-12-18 · img.response.special
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* sample(
      "images/failure-" + moderation_stage,
      special,
      responses(body(), [failed, report], live("Unable", "image"), {
        complete: { tool_usage: toolUsage(0) },
      }),
    );
  }
  for (const [name, invalid, param] of [
    ["negative", { partial_images: -1 }, "partial_images"],
    ["four", { partial_images: 4 }, "partial_images"],
    [
      "gif-preview",
      { output_format: "gif", partial_images: 1 },
      "partial_images",
    ],
    [
      "gif-mask",
      { output_format: "gif", input_image_mask: mask },
      "input_image_mask",
    ],
    [
      "gif-compression",
      { output_format: "gif", output_compression: 10 },
      "output_compression",
    ],
    ["gif-frames", { output_format: "gif", frame_count: 1 }, "frame_count"],
    ["svg-on-png", { output_format: "png", svg: { model: author } }, "svg"],
    [
      "mask-double",
      { input_image_mask: { ...mask, file_id: "file-1" } },
      "input_image_mask",
    ],
    ["markup", { markup: { file_id: "file-overlay" } }, "markup"],
  ] as const)
    // Sources checked 2026-12-18 · img.response.tool
    // https://developers.openai.com/api/docs/guides/tools-image-generation
    // https://developers.openai.com/api/reference/resources/responses/methods/create
    yield* badResponse(
      "image/hosted/invalid-" + name,
      cap,
      editing(invalid),
      "tools[0]." + param,
      "Unsupported hosted image option.",
    );
}

function* grok(): Plan {
  const provider = "grok-4.7";
  const create = (
    action: string | undefined,
    input: unknown,
    extra: Obj = {},
  ) =>
    responseInput(
      input,
      { tools: [{ ...tool, ...(action ? { action } : {}) }], ...extra },
      provider,
    );
  const made = imageItem("ig_42_call-11", jpeg, [], {
    prompt: "A harbor flag.",
  });
  const changed = imageItem("ie_42_call-12", jpegDraft, [], {
    prompt: "A blue harbor flag.",
  });
  const wire = (q: Obj, img: Item, id: string) =>
    responses(
      q,
      [img, outputMessage(["Blue", " panel."], "msg_" + id)],
      textGate,
      {
        id,
        common: { previous_response_id: q.previous_response_id ?? null },
        usage: {
          input_tokens: 66,
          output_tokens: 101,
          total_tokens: 167,
          server_side_tool_usage_details: { image_generation_calls: 1 },
        },
      },
    );
  const cases = (id: string, calls: Generation[]) =>
    variants(
      "image/grok-tool/" + id,
      "img.grok.tool",
      both,
      (mode) => responsesTarget(provider, mode),
      (mode) =>
        calls.map((w, i) => nativeGeneration(mode, responsesAPI, timed(w, i))),
    );
  for (const action of [undefined, "auto", "generate"]) {
    // Sources checked 2026-12-18 · img.grok.tool
    // https://docs.grok.com/developers/tools/image-generation
    yield* cases("generation-" + (action ?? "omitted"), [
      wire(create(action, prompt), made, "resp_grok01"),
    ]);
  }
  // Sources checked 2026-12-18 · img.grok.tool
  // https://docs.grok.com/developers/tools/image-generation
  yield* cases("edit", [
    wire(
      create("edit", [
        user([text(instruction), { type: "input_image", image_url: hosted }]),
      ]),
      changed,
      "resp_grok02",
    ),
  ]);
  const chained = responses(
    create("auto", "Generate the flag, describe it, then edit the left panel."),
    [made, intro, changed],
    live("A harbor", signal(jpegDraft, "media", 2)),
    {
      usage: {
        input_tokens: 80,
        output_tokens: 212,
        total_tokens: 292,
        server_side_tool_usage_details: { image_generation_calls: 2 },
      },
    },
  );
  const release = chained.events.findIndex(
    (e) => e.type === "response.output_text.delta",
  );
  chained.gate = {
    ...live("A harbor", signal(jpegDraft, "media", 2)),
    prefix: generationFrames(
      "sse",
      responsesAPI,
      chained.events.slice(0, release + 1),
    ),
  };
  // Sources checked 2026-12-18 · img.grok.tool
  // https://docs.grok.com/developers/tools/image-generation
  yield* cases("chain", [chained]);
  // Sources checked 2026-12-18 · img.grok.tool
  // https://docs.grok.com/developers/tools/image-generation
  yield* cases("continue", [
    wire(create("auto", prompt), made, "resp_grok01"),
    wire(
      create("edit", instruction, { previous_response_id: "resp_grok01" }),
      changed,
      "resp_grok02",
    ),
  ]);
  // Sources checked 2026-12-18 · img.grok.tool
  // https://docs.grok.com/developers/tools/image-generation
  yield* cases("history", [
    wire(
      create("edit", [
        user(prompt),
        made.full,
        outputMessage(["Blue", " panel."], "msg_resp_grok01").full,
        user(instruction),
      ]),
      changed,
      "resp_grok02",
    ),
  ]);
}

export function* hostedImages(): Plan {
  yield* drawings();
  yield* followups();
  yield* formats();
  yield* grok();
}
