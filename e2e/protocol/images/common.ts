import {
  both,
  json,
  live,
  named,
  request,
  signal,
  stream,
  type Gate,
  type Mode,
  type Obj,
  type Pair,
  type Reply,
  type Request,
  type Target,
  type Upload,
} from "../contract";
import { route, same, variants, type Plan } from "../examples";
import { openaiError } from "../fixtures/errors";
import {
  b64,
  fieldPart,
  filePart,
  gif2,
  gif9,
  gif16,
  jpeg,
  jpegDraft,
  png,
  pngURI,
  webp,
  webpDraft,
  webpTransparent,
  webpTransparentDraft,
} from "../fixtures/media";

export type Operation = "generation" | "edit";
export type Raster = "png" | "jpeg" | "webp";
export type Wire = (mode: Mode) => Request;
export const sun = "gpt-image-2.6-sunburst";
export const flare = "gpt-image-2.6-flare";
export const summer = "gpt-image-2.5-sunburst";
export const quick = "gpt-image-2.5-flare";
export const square = "1024x1024";
export const created = 1798000100;
export const generatePath = "/v1/images/generations";
export const editPath = "/v1/images/edits";
export const variationPath = "/v1/images/variations";
export const prompt = "A clean two-tone harbor flag. Include the word 船.";
export const instruction =
  "Make the left panel blue. Keep the right panel unchanged.";
export const animation = "Alternate the blue and green panels in a short loop.";
export const vectorPrompt = "A simple blue square with an editable path.";
export const hosted =
  "https://images.example.invalid/pier.png?rev=2&ref=north%2Fsouth";
export const publicMask = "https://images.example.invalid/mask.png";
export const publicMarkup = "https://images.example.invalid/overlay.png";
export const reference = { image_url: pngURI(png(1)) };
export const sourceId = { file_id: "file-image012" };
export const mask = { image_url: pngURI(png("alpha")) };
export const markup = { image_url: pngURI(png("markup")) };
export const url = { image_url: hosted };
export const attachment = (
  name: string,
  bytes: string,
  filename = name + ".png",
) => filePart(name, filename, "image/png", bytes);
export const pixels = (name = "image") =>
  attachment(name, png(1), "source.png");
export const imageTarget = (model = sun, extra: Partial<Target> = {}) =>
  route("openai_image", model, extra);
export const source = (model = sun, extra: Obj = {}) => ({
  model,
  prompt,
  ...extra,
});
export const edit = (extra: Obj = {}, model = sun) => ({
  model,
  prompt: instruction,
  images: [reference],
  ...extra,
});
export const prefix = (op: Operation) =>
  op === "edit" ? "image_edit" : "image_generation";
export const path = (op: Operation) =>
  op === "edit" ? editPath : generatePath;
export const value = (mode: Mode, count = 2) =>
  mode === "sse" ? { stream: true, partial_images: count } : {};
export const input =
  (op: Operation, q: Obj, count = 2): Wire =>
  (mode) =>
    request(path(op), { ...q, ...value(mode, count) });
export const fields = (obj: Record<string, string | number | boolean>) =>
  Object.entries(obj).map(([key, value]) => fieldPart(key, value));
export const form =
  (parts: Upload[], count = 2, url = editPath): Wire =>
  (mode) =>
    request(url, undefined, {
      multipart:
        mode === "json"
          ? parts
          : [
              ...parts,
              fieldPart("stream", true),
              fieldPart("partial_images", count),
            ],
    });
export const pngs = (n: number, width = 1024, height = width) =>
  Array.from({ length: n }, (_, i) => png(12 + i, width, height));
export const fidelity =
  "The provider emits a single finished image. This case proves framing only.";

export interface Render {
  model?: string;
  requestedModel?: string;
  format?: Raster;
  size?: string;
  background?: "opaque" | "transparent";
  quality?: string;
  safety?: string | null;
  n?: number;
  pictures?: string[];
  previews?: string[];
  usage?: Obj;
  jsonExtra?: Obj;
  finalExtra?: Obj;
}

export function spending(op: Operation, n = 1, tokens = 19) {
  const image_tokens = op === "edit" ? 512 : 0;
  const input_tokens = image_tokens + tokens;
  const output_tokens = 1056 * n;
  return {
    input_tokens,
    input_tokens_details: { text_tokens: tokens, image_tokens },
    output_tokens,
    total_tokens: input_tokens + output_tokens,
  };
}
export const outputDetails = (n = 1) => ({
  image_tokens: 1024 * n,
  text_tokens: 32 * n,
});

/** Encode small binary controls with the same dimensions as the declared raster. */
export function images(op: Operation, spec: Render = {}) {
  const {
    format = "png",
    size = square,
    quality = "high",
    model = sun,
    n = 1,
    background = "opaque",
    safety,
  } = spec;
  const [width, height] = size.split("x").map(Number);
  const alpha = background === "transparent";
  const defaults = () => {
    if (format === "webp") return [alpha ? webpTransparent : webp];
    if (format === "jpeg") return [jpeg];
    if (alpha) return [png("layer", width, height)];
    if (op === "edit" && n === 1) return [png("edited", width, height)];
    return pngs(n, width, height);
  };
  const preview = () => {
    if (format === "webp") return [alpha ? webpTransparentDraft : webpDraft];
    if (format === "jpeg") return [jpegDraft];
    if (alpha) return [png("markup", width, height)];
    return [png(101, width, height), png(102, width, height)];
  };
  const pictures = spec.pictures ?? defaults();
  const previews = spec.previews ?? preview();
  const usage = spec.usage ?? spending(op, pictures.length);
  const metadata = { background, quality, size, output_format: format };
  const identity = {
    model,
    ...(safety !== undefined ? { safety_identifier: safety } : {}),
  };
  const result = {
    created,
    ...identity,
    ...metadata,
    data: pictures.map((b64_json) => ({ b64_json })),
    usage: { ...usage, output_tokens_details: outputDetails(pictures.length) },
    ...spec.jsonExtra,
  };
  const progress = previews.map((b64_json, partial_image_index) => ({
    type: prefix(op) + ".partial_image",
    b64_json,
    partial_image_index,
    created_at: created + partial_image_index,
    ...metadata,
  }));
  const final = pictures.map((b64_json, index) => ({
    type: prefix(op) + ".completed",
    created_at: created + 4 + index,
    ...metadata,
    b64_json,
    ...identity,
    usage,
    ...spec.finalExtra,
  }));
  const frames = [...progress, ...final].map(named);
  const gate = previews.length
    ? live(
        signal(previews[0], "media", 0),
        signal(previews[1] ?? pictures[0], "media"),
      )
    : undefined;
  return { result, progress, final, frames, gate, pictures, previews };
}

export function imageReply(
  mode: Mode,
  op: Operation,
  spec: Render = {},
): Reply {
  const record = images(op, spec);
  return mode === "json"
    ? json(record.result)
    : stream("sse", record.frames, { fragment: true });
}

export function imagePair(
  mode: Mode,
  wire: Wire,
  op: Operation,
  spec: Render,
  origin?: Request,
): Pair {
  const gate =
    mode === "json"
      ? undefined
      : (images(op, spec).gate ?? { control: "terminal-only" as const });
  return same(wire(mode), imageReply(mode, op, spec), gate, origin);
}

export function raster(
  id: string,
  cap: string,
  wire: Wire,
  op: Operation,
  spec: Render = {},
  note?: string,
): Plan {
  return variants(
    "image/" + id,
    cap,
    both,
    imageTarget(spec.requestedModel ?? spec.model),
    (mode) => imagePair(mode, wire, op, spec),
    note ??
      (spec.n && spec.n > 1
        ? "Synthetic multi-output stream. The provider repeats its cumulative usage for each finished image."
        : undefined),
  );
}

export const invalid = (
  param: string | null,
  message: string,
  code = "invalid_value",
) => openaiError("json", message, param, code);
export function reject(
  id: string,
  tags: string,
  wire: Wire,
  ptr: string | null,
  message: string,
  model = sun,
  ...[reply = invalid(ptr, message), note]: [reply?: Reply, note?: string]
) {
  return variants(
    "image/" + id,
    tags,
    both,
    imageTarget(model),
    (mode) =>
      same(
        wire(mode),
        reply,
        mode === "sse" ? { control: "rejected" } : undefined,
      ),
    note,
  );
}
export const heldMedia = (first: string, later: string): Gate =>
  live(signal(first, "media"), signal(later, "media"));

/** The delay in the synthetic GIF control blocks is in centiseconds. The request stays in milliseconds. */
export function gif(frames: 2 | 9 | 16, centiseconds: number) {
  const bytes = Buffer.from({ 2: gif2, 9: gif9, 16: gif16 }[frames], "base64");
  const control = Buffer.from([0x21, 0xf9, 0x04]);
  for (
    let i = bytes.indexOf(control);
    i >= 0;
    i = bytes.indexOf(control, i + 8)
  )
    bytes.writeUInt16LE(centiseconds, i + 4);
  return bytes.toString("base64");
}

export const markupXML = b64(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024"><title>船</title><g id="panel"><path d="M0 0h1024v1024H0Z" fill="#2353df"/></g><g id="title"><text x="96" y="220" fill="#fff">船</text></g></svg>',
);
export const author = "gpt-6.3-astra";
export const svgUsage = {
  model: author,
  input_tokens: 572,
  output_tokens: 358,
  reasoning_tokens: 154,
  total_tokens: 930,
};
