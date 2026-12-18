import { readFileSync } from "node:fs";
import { join } from "node:path";
import { deflateSync } from "node:zlib";
import type { Upload } from "../contract";

/** Local test vectors only. The encoded signals contain color blocks and short single-frequency tones. */
function vector(name: string) {
  return readFileSync(join(import.meta.dir, "data", name)).toString("base64");
}

export const boardZip = vector("board.zip");
export const jpeg = vector("pixels.jpg");
export const landscape = vector("landscape.jpg");
const wide = Buffer.from(landscape, "base64");
// TIFF orientation 6 turns a stored 1536x1024 JPEG into a displayed 1024x1536 portrait.
export const orientedJPEG = Buffer.concat([
  wide.subarray(0, 2),
  Buffer.from(
    "ffe1002245786966000049492a0008000000010012010300010000000600000000000000",
    "hex",
  ),
  wide.subarray(2),
]).toString("base64");
export const jpegDraft = vector("preview.jpg");
export const webpDraft = vector("preview.webp");
export const webpTransparent = vector("alpha.webp");
export const webpTransparentDraft = vector("draft-alpha.webp");
export const rgb = vector("no-alpha.png");
export const webp = vector("pixels.webp");
export const still = vector("single.gif");
export const gif2 = vector("frames2.gif");
export const gif9 = vector("frames9.gif");
export const gif16 = vector("frames16.gif");
export const clip = vector("clip.mp4");
export const movies = {
  av1: vector("av1.mp4"),
  hevc: vector("hevc.mov"),
  vp9: vector("vp9.mp4"),
  h264: vector("frames-32.mp4"),
  longer: vector("frames-33.mp4"),
  maximum: vector("frames-120.mp4"),
  over: vector("frames-121.mp4"),
};
export const mp3 = vector("tone.mp3");
export const aac = vector("tone.aac");
export const webm = vector("tone.webm");
export const ogg = vector("tone.ogg");
export const m4a = vector("tone.m4a");
export const flac = vector("tone.flac");

export const b64 = (input: string) => Buffer.from(input).toString("base64");
export const uri = (type: string, bytes: string) =>
  "data:" + type + ";base64," + bytes;
export const pngURI = (bytes: string) => uri("image/png", bytes);
export const inline = (mimeType: string, data: string) => ({
  inlineData: { mimeType, data },
});
export const filePart = (
  name: string,
  filename: string,
  mime: string,
  value: string,
): Upload => ({
  name,
  filename,
  mime,
  value,
  binary: true,
});
export const fieldPart = (
  name: string,
  value: string | number | boolean,
): Upload => ({
  name,
  value: String(value),
});

function u32(number: number) {
  const result = Buffer.alloc(4);
  result.writeUInt32BE(number >>> 0);
  return result;
}

const crc32 = Uint32Array.from({ length: 256 }, (_, i) => {
  let value = i;
  for (let bit = 0; bit < 8; bit++)
    value = (value >>> 1) ^ (value & 1 ? 0xedb88320 : 0);
  return value;
});
function chunk(name: string, payload = Buffer.alloc(0)) {
  const data = Buffer.concat([Buffer.from(name), payload]);
  let crc = -1;
  for (const byte of data) crc = (crc >>> 8) ^ crc32[(crc ^ byte) & 255];
  return Buffer.concat([u32(payload.length), data, u32(~crc)]);
}

const images = new Map<string, string>();
type Style =
  | number
  | "alpha"
  | "binary"
  | "markup"
  | "layer"
  | "edited"
  | "black"
  | "threshold"
  | "boxed"
  | "inset-alpha"
  | "inset-binary"
  | "inset-result";

/**
 * Return an RGBA PNG. The left third identifies the edit region.
 * Alpha 0 in Images and white in Gemini select the same pixels.
 */
export function png(style: Style = 1, width = 1024, height = width) {
  const key = [style, width, height].join("-");
  const cached = images.get(key);
  if (cached) return cached;
  const black = [0, 0, 0, 255];
  const clear = [0, 0, 0, 0];
  const [left, right] =
    style === "alpha"
      ? [clear, black]
      : style === "black"
        ? [black, black]
        : style === "threshold"
          ? [
              [128, 128, 128, 255],
              [127, 127, 127, 255],
            ]
          : typeof style === "number" && style < 0
            ? [[(-style * 47) % 256, 62, 161, 215], clear]
            : style === "binary"
              ? [[255, 255, 255, 255], black]
              : style === "markup"
                ? [[236, 45, 67, 210], clear]
                : style === "inset-alpha" || style === "inset-binary"
                  ? [black, black]
                  : style === "inset-result" || style === "boxed"
                    ? [
                        [71, 90, 235, 255],
                        [4, 41, 110, 255],
                      ]
                    : style === "edited"
                      ? [
                          [43, 82, 219, 255],
                          [4, 41, 110, 255],
                        ]
                      : style === "layer"
                        ? [[116, 65, 212, 125], clear]
                        : [
                            [(style * 71) % 256, 90, 235, 255],
                            [4, (style * 41) % 256, 110, 255],
                          ];
  // Indexed color keeps large opaque test images well below their decoded surface size.
  if (width * height >= 16_000_000 && left[3] === 255 && right[3] === 255) {
    const header = Buffer.concat([
      u32(width),
      u32(height),
      Buffer.from([1, 3, 0, 0, 0]),
    ]);
    const palette = Buffer.from([...left.slice(0, 3), ...right.slice(0, 3)]);
    const row = Buffer.alloc(1 + Math.ceil(width / 8));
    for (let x = Math.floor(width / 3); x < width; x++)
      row[1 + (x >> 3)] |= 128 >> (x % 8);
    const bytes = deflateSync(Buffer.alloc(row.length * height).fill(row));
    const image = Buffer.concat([
      Buffer.from("89504e470d0a1a0a", "hex"),
      chunk("IHDR", header),
      chunk("PLTE", palette),
      chunk("IDAT", bytes),
      chunk("IEND"),
    ]).toString("base64");
    images.set(key, image);
    return image;
  }
  const header = Buffer.concat([
    u32(width),
    u32(height),
    Buffer.from([8, 6, 0, 0, 0]),
  ]);
  const row = Buffer.alloc(1 + width * 4);
  const boundary = 1 + 4 * Math.floor(width / 3);
  row.fill(Buffer.from(left), 1, boundary);
  row.fill(Buffer.from(right), boundary);
  const pixels = Buffer.alloc(row.length * height).fill(row);
  if (
    style === "inset-alpha" ||
    style === "inset-binary" ||
    style === "inset-result"
  ) {
    const paint = Buffer.from(
      style === "inset-alpha"
        ? clear
        : style === "inset-binary"
          ? [255, 255, 255, 255]
          : [22, 95, 247, 255],
    );
    for (let y = 128; y < 800; y++) {
      const first = y * row.length + 1;
      pixels.fill(paint, first + 320 * 4, first + (y < 512 ? 672 : 1344) * 4);
    }
  }
  if (style === "boxed") {
    const red = Buffer.from([255, 0, 0, 255]);
    for (let y = 32; y < 992; y++) {
      const at = y * row.length + 1;
      if (y < 40 || y >= 984) pixels.fill(red, at + 32 * 4, at + 332 * 4);
      else
        for (const x of [32, 324])
          pixels.fill(red, at + x * 4, at + (x + 8) * 4);
    }
  }
  const compressed = deflateSync(pixels, { level: 6 });
  const image = Buffer.concat([
    Buffer.from("89504e470d0a1a0a", "hex"),
    chunk("IHDR", header),
    chunk("IDAT", compressed),
    chunk("IEND"),
  ]).toString("base64");
  images.set(key, image);
  return image;
}

/** Produce an exact byte count without modifying pixels or sending a malformed upload. */
export function paddedPNG(size: number, style: Style = 1) {
  const original = Buffer.from(png(style), "base64");
  const comment = Buffer.alloc(size - original.length - 12, 0x61);
  comment.write("Comment\0");
  return Buffer.concat([
    original.subarray(0, -12),
    chunk("tEXt", comment),
    original.subarray(-12),
  ]).toString("base64");
}

/** A two-frame PNG for endpoints that inspect the animation control chunks. */
export function animatedPNG(width = 320) {
  const signature = Buffer.from("89504e470d0a1a0a", "hex");
  const header = Buffer.concat([
    u32(width),
    u32(width),
    Buffer.from([8, 6, 0, 0, 0]),
  ]);
  const control = (n: number) =>
    chunk(
      "fcTL",
      Buffer.concat([
        u32(n),
        u32(width),
        u32(width),
        u32(0),
        u32(0),
        Buffer.from([0, 1, 0, 10, 0, 0]),
      ]),
    );
  const frame = (red: number) => {
    const row = Buffer.concat([
      Buffer.from([0]),
      Buffer.alloc(width * 4).fill(Buffer.from([red, 85, 200, 255])),
    ]);
    return deflateSync(Buffer.alloc(row.length * width).fill(row));
  };
  return Buffer.concat([
    signature,
    chunk("IHDR", header),
    chunk("acTL", Buffer.concat([u32(2), u32(0)])),
    control(0),
    chunk("IDAT", frame(220)),
    control(1),
    chunk("fdAT", Buffer.concat([u32(2), frame(20)])),
    chunk("IEND"),
  ]).toString("base64");
}

export const smallPNG = png(7, 64);
export const imageURI = pngURI(smallPNG);
export const svg = b64(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><title>蓝</title><rect width="512" height="512" fill="#2474ca"/></svg>',
);

/** Raw, mono, signed 16-bit little-endian samples. */
export function pcm(rate = 24000, frames = rate / 10, frequency = 300) {
  const data = Buffer.alloc(frames * 2);
  for (let i = 0; i < frames; i++)
    data.writeInt16LE(
      Math.round(3000 * Math.sin((i * 2 * Math.PI * frequency) / rate)),
      i * 2,
    );
  return data.toString("base64");
}

export function wave(
  rate = 16000,
  channels: 1 | 2 | 4 = 1,
  frames = rate / 10,
) {
  const samples = Buffer.alloc(frames * 2 * channels);
  for (let c = 0; c < channels; c++) {
    const channel = Buffer.from(pcm(rate, frames, 300 + c * 47), "base64");
    for (let i = 0; i < frames; i++)
      samples.writeInt16LE(channel.readInt16LE(2 * i), 2 * (channels * i + c));
  }
  const header = Buffer.alloc(44);
  header.write("RIFF");
  header.writeUInt32LE(36 + samples.length, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(channels, 22);
  header.writeUInt32LE(rate, 24);
  header.writeUInt32LE(rate * channels * 2, 28);
  header.writeUInt16LE(2 * channels, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(samples.length, 40);
  return Buffer.concat([header, samples]).toString("base64");
}

export function pages(count = 1, padding = 0) {
  const media = [0, 0, 612, 792].join(" ");
  const kids = Array.from({ length: count }, (_, n) => n * 2 + 4 + " 0 R");
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [" + kids.join(" ") + "] /Count " + count + " >>",
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
  ];
  for (let i = 0; i < count; i++) {
    const content =
      "BT /F1 18 Tf 72 740 Td (North pier 09:35 - page " +
      (i + 1) +
      ") Tj ET\n";
    objects.push(
      "<< /Type /Page /Parent 2 0 R /MediaBox [" +
        media +
        "] /Resources << /Font << /F1 3 0 R >> >> /Contents " +
        (5 + 2 * i) +
        " 0 R >>",
      "<< /Length " + content.length + " >>\nstream\n" + content + "endstream",
    );
  }
  let doc = "%PDF-1.4\n" + " ".repeat(padding);
  const rows = ["0000000000 65535 f \n"];
  objects.forEach((body, i) => {
    rows.push(String(doc.length).padStart(10, "0") + " 00000 n \n");
    doc += i + 1 + " 0 obj\n" + body + "\nendobj\n";
  });
  const offset = doc.length;
  doc += "xref\n0 " + rows.length + "\n" + rows.join("");
  doc +=
    "trailer\n<< /Size " +
    rows.length +
    " /Root 1 0 R >>\nstartxref\n" +
    offset +
    "\n%%EOF\n";
  return b64(doc);
}

export const pdf = pages();
/** Align the PDF byte length while keeping the cross-reference offsets correct. */
export function paddedPDF(size: number) {
  const sample = Buffer.from(pdf, "base64").toString("ascii");
  const offset = Number(/startxref\n(\d+)/.exec(sample)![1]);
  const offsetGrowth =
    String(size - sample.length + offset).length - String(offset).length;
  return pages(1, size - sample.length - offsetGrowth);
}
export const pdfURI = uri("application/pdf", pdf);
