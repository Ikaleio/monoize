import {
  data,
  done,
  json,
  named,
  request,
  stream,
  type Mode,
  type Obj,
  type Reply,
} from "../contract";
import { generationReply } from "../examples";
import { png, pngURI } from "../fixtures/media";
import {
  astra,
  responseInput,
  responses,
  responsesAPI,
} from "../fixtures/responses";
import { distinct, unixTime } from "../match";
import { text as inputText, user } from "../responses/common";
import { toolUsage } from "../responses/search";
import {
  attachment,
  created,
  editPath,
  fields,
  form,
  generatePath,
  heldMedia,
  instruction,
  mask,
  pixels,
  prompt,
  reference,
  square,
  sun,
  type Operation,
} from "./common";
import { imageItem } from "./hosted";
import { preview } from "./router";

export const bridge = "image/translate/";

export const raw = png(1);

export const draft = png(152);

export const later = png(153);

export const goal = png("edited");

export const previewGate = heldMedia(draft, later);

export const shape = {
  output_format: "png",
  background: "opaque",
  quality: "high",
  size: square,
};

export const common = {
  input_tokens: 26,
  input_tokens_details: { text_tokens: 26, image_tokens: 0 },
  output_tokens: 1120,
  total_tokens: 1146,
};

const editing = {
  ...common,
  input_tokens: 1050,
  input_tokens_details: { text_tokens: 26, image_tokens: 1024 },
  total_tokens: 2170,
};

export const pricing = (edit: boolean) => ({
  prompt_tokens: edit ? 1050 : 26,
  completion_tokens: 1120,
  total_tokens: edit ? 2170 : 1146,
});

export const detail = (edit: boolean) => (edit ? editing : common);

export const routerModel = "openai/" + sun;

export const basic = (op: Operation) => (op === "edit" ? instruction : prompt);

export const routeTag = (op: Operation) =>
  op === "edit" ? "img.cross.edit" : "img.cross.create";

export const output = (op: Operation) => (op === "edit" ? goal : png(58));

export const streamControl = (mode: Mode) =>
  mode === "json" ? {} : { stream: true, partial_images: 2 };

export function imagesRequest(
  mode: Mode,
  op: Operation,
  model: string,
  segment: Obj = {},
  upload = false,
) {
  if (op === "edit" && upload)
    return form([
      ...fields({ model, prompt: instruction, ...shape }),
      pixels("image[]"),
      attachment("image[]", png(11), "reference.png"),
    ])(mode);
  return request(op === "edit" ? editPath : generatePath, {
    model,
    prompt: basic(op),
    ...shape,
    ...streamControl(mode),
    ...(op === "edit"
      ? { images: [reference, { image_url: pngURI(png(11)) }] }
      : {}),
    ...segment,
  });
}

export function imageOutput(
  mode: Mode,
  op: Operation,
  model: string,
  known: boolean,
  usage?: Obj,
): Reply {
  const result = output(op);
  const namespace = op === "edit" ? "image_edit" : "image_generation";
  if (mode === "json")
    return json({
      created,
      ...shape,
      model,
      data: [{ b64_json: result }],
      ...(usage ? { usage } : {}),
    });
  const progress = [draft, later].map((b64_json, partial_image_index) =>
    named({
      type: namespace + ".partial_image",
      partial_image_index,
      b64_json,
      ...shape,
      created_at: known
        ? created + partial_image_index
        : unixTime("preview-" + partial_image_index),
    }),
  );
  return stream(
    "sse",
    [
      ...progress,
      named({
        type: namespace + ".completed",
        b64_json: result,
        ...shape,
        model,
        created_at: created + 2,
        usage,
      }),
    ],
    { fragment: true },
  );
}

export function routerReply(mode: Mode, op: Operation, bill: Obj) {
  const b64_json = output(op);
  const media_type = "image/png";
  if (mode === "json")
    return json({ created, data: [{ b64_json, media_type }], usage: bill });
  return stream("sse", [
    preview(draft, 0),
    preview(later, 1),
    data({
      type: "image_generation.completed",
      created: created + 2,
      b64_json,
      media_type,
      usage: bill,
    }),
    done,
  ]);
}

export function hostedBody(mode: Mode, op: Operation, masked = false) {
  const tool = {
    type: "image_generation",
    model: sun,
    action: op === "edit" ? "edit" : "generate",
    ...shape,
    ...(masked ? { input_image_mask: mask } : {}),
    ...(mode === "json" ? {} : { partial_images: 2 }),
  };
  const modelInput =
    op === "generation"
      ? prompt
      : [
          user([
            inputText(instruction),
            {
              type: "input_image",
              image_url: reference.image_url,
              detail: "auto",
            },
            { type: "input_image", image_url: pngURI(png(11)), detail: "auto" },
          ]),
        ];
  return responseInput(
    modelInput,
    { tools: [tool], tool_choice: { type: "image_generation" } },
    astra,
  );
}

export function toolOutput(
  mode: Mode,
  body: Obj,
  op: Operation,
  fromTool: boolean,
) {
  const id = fromTool ? "ig_demo" : distinct("generated-image", "hosted");
  const item = imageItem(
    id,
    output(op),
    mode === "json" ? [] : [draft, later],
    { action: op === "edit" ? "edit" : "generate", ...shape },
    shape,
  );
  const result = responses(body, [item], previewGate, {
    id: fromTool ? "resp_picture" : distinct("generated-response", "hosted"),
    created: fromTool ? created : unixTime("created"),
    completed: fromTool ? created + 2 : unixTime("completed"),
    usage: fromTool
      ? {
          input_tokens: 33,
          input_tokens_details: { cached_tokens: 0 },
          output_tokens: 11,
          output_tokens_details: { reasoning_tokens: 5 },
          total_tokens: 44,
        }
      : null,
    complete: { tool_usage: toolUsage(0, detail(op === "edit")) },
  });
  return generationReply(mode, responsesAPI, result);
}

export const artifact = "{{origin}}/delivery/first.png";

export const artifact2 = "{{origin}}/delivery/second.png";

export const file = (url: string) =>
  request(url.replace("{{origin}}", ""), undefined, {
    method: "GET",
    auth: "none",
  });

export const external = (bytes: string): Reply => ({
  headers: { "content-type": "image/png" },
  bytes,
});

export const pollPath = "/v1/predictions/cky59275mdrm80cpw83rcn0000";

export const locations = {
  get: "{{origin}}" + pollPath,
  cancel: "{{origin}}" + pollPath + "/cancel",
  web: "https://replicate.com/p/cky59275mdrm80cpw83rcn0000",
};
