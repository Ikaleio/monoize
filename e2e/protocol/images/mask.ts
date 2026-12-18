import { inflateSync } from "node:zlib";

export interface Mask {
  scheme: "alpha" | "binary";
  region?: "inset";
  representation: "base64" | "data-url";
  width: number;
  height: number;
  encodedExample: string;
}

const fail = (reason: string): never => {
  throw new Error(reason);
};
function paeth(a: number, b: number, c: number) {
  const p = a + b - c;
  const da = Math.abs(p - a),
    db = Math.abs(p - b),
    dc = Math.abs(p - c);
  return da <= db && da <= dc ? a : db <= dc ? b : c;
}

function decodeMask(mask: Mask, actual: unknown) {
  if (typeof actual !== "string") return fail("Mask must be a string.");
  const prefix =
    mask.representation === "base64" ? "" : "data:image/png;base64,";
  if (!actual.startsWith(prefix)) fail("Expected a PNG data URL.");
  const encoded = actual.slice(prefix.length);
  const bytes = Buffer.from(encoded, "base64");
  if (
    bytes.toString("base64") !== encoded ||
    bytes.subarray(0, 8).toString("hex") !== "89504e470d0a1a0a"
  )
    fail("Invalid PNG mask bytes.");
  let type = -1;
  let bits = 0;
  let palette: Buffer | undefined;
  let alpha: Buffer | undefined;
  const chunks: Buffer[] = [];
  let eof = false;
  for (let i = 8; i < bytes.length;) {
    const length = bytes.readUInt32BE(i);
    if (i + 12 + length > bytes.length || eof)
      fail("Invalid mask chunk length.");
    const block = bytes.toString("ascii", i + 4, i + 8);
    const raw = bytes.subarray(i + 8, i + 8 + length);
    let crc = -1;
    for (let j = i + 4; j < i + 8 + length; j++) {
      crc ^= bytes[j];
      for (let k = 0; k < 8; k++)
        crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
    }
    if (~crc >>> 0 !== bytes.readUInt32BE(i + 8 + length))
      fail("Bad mask checksum.");
    if (block === "IHDR") {
      if (
        i !== 8 ||
        raw.length !== 13 ||
        raw.readUInt32BE(0) !== mask.width ||
        raw.readUInt32BE(4) !== mask.height
      )
        fail("Mask dimensions differ from the source image.");
      bits = raw[8];
      type = raw[9];
      if (raw[10] || raw[11] || raw[12])
        fail("Expected a noninterlaced PNG mask.");
    }
    if (block === "PLTE") palette = raw;
    if (block === "tRNS") alpha = raw;
    if (block === "IDAT") chunks.push(raw);
    if (block === "IEND") eof = true;
    i += 12 + length;
  }
  const channels = [1, 0, 3, 1, 2, 0, 4][type];
  if (
    !eof ||
    !channels ||
    ![1, 2, 4, 8, 16].includes(bits) ||
    (channels > 1 && bits < 8) ||
    (type === 3 && (!palette || bits > 8))
  )
    fail("Unsupported PNG mask encoding.");
  if (
    mask.scheme === "alpha" &&
    type !== 4 &&
    type !== 6 &&
    !(type === 3 && alpha)
  )
    fail("An Images mask must contain an alpha channel.");
  const stride = Math.ceil((channels * bits) / 8);
  const line = Math.ceil((mask.width * channels * bits) / 8);
  const expected = mask.height * (1 + line);
  const raw = inflateSync(Buffer.concat(chunks), { maxOutputLength: expected });
  if (raw.length !== expected) fail("Incorrect scanline count.");
  return { type, bits, palette, alpha, channels, stride, line, raw };
}

/** Compare the editable area, independent of the converted PNG's filters, palette and compression. */
export function compareMask(mask: Mask, actual: unknown) {
  const { type, bits, palette, alpha, channels, stride, line, raw } =
    decodeMask(mask, actual);
  const max = 2 ** bits - 1;
  let prev = Buffer.alloc(line);
  for (let y = 0; y < mask.height; y++) {
    const offset = y * (line + 1);
    const filter = raw[offset];
    const row = Buffer.alloc(line);
    for (let i = 0; i < line; i++) {
      const a = row[i - stride] ?? 0;
      const b = prev[i];
      const c = prev[i - stride] ?? 0;
      if (filter > 4) fail("Invalid PNG scanline filter.");
      row[i] =
        raw[offset + i + 1] +
        (filter === 0
          ? 0
          : filter === 1
            ? a
            : filter === 2
              ? b
              : filter === 3
                ? (a + b) >> 1
                : paeth(a, b, c));
    }
    const sample = (n: number) =>
      bits === 16
        ? row.readUInt16BE(n * 2)
        : (row[(n * bits) >> 3] >> (8 - bits - ((n * bits) % 8))) & max;
    for (let x = 0; x < mask.width; x++) {
      const expectedEdit =
        mask.region === "inset"
          ? x >= 320 &&
            x < 1344 &&
            y >= 128 &&
            y < 800 &&
            !(x >= 672 && y < 512)
          : x < Math.floor(mask.width / 3);
      const at = x * channels;
      const value = sample(at);
      let opacity =
        type === 4 || type === 6 ? sample(at + channels - 1) / max : 1;
      if (type === 3) {
        if (!palette || value * 3 + 2 >= palette.length)
          fail("Invalid palette index.");
        opacity = (alpha?.[value] ?? 255) / 255;
      }
      if (type === 0 && alpha) {
        if (alpha.length < 2) fail("Invalid grayscale tRNS chunk.");
        if (value === alpha.readUInt16BE()) opacity = 0;
      }
      if (type === 2 && alpha) {
        if (alpha.length < 6) fail("Invalid RGB tRNS chunk.");
        if (
          value === alpha.readUInt16BE() &&
          sample(at + 1) === alpha.readUInt16BE(2) &&
          sample(at + 2) === alpha.readUInt16BE(4)
        )
          opacity = 0;
      }
      let correct = opacity === (expectedEdit ? 0 : 1);
      if (mask.scheme === "binary") {
        correct = opacity === 1;
        for (let c = 0; c < 3; c++) {
          const channel =
            type === 3
              ? palette![value * 3 + c]
              : sample(at + (type === 2 || type === 6 ? c : 0));
          if (channel !== (expectedEdit ? (type === 3 ? 255 : max) : 0))
            correct = false;
        }
      }
      if (!correct)
        fail(
          "Expected " +
            (expectedEdit ? "editable" : "protected") +
            " pixel at (" +
            x +
            ", " +
            y +
            ").",
        );
    }
    prev = row;
  }
}
