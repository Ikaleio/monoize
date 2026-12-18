import { gunzipSync, gzipSync } from "node:zlib";
import type { IncomingHttpHeaders } from "node:http";
import type { Feed, Frame, Headers, Reply, Request, Upload } from "./contract";

const text = (bytes: Uint8Array) =>
  new TextDecoder("utf-8", { fatal: true }).decode(bytes);

export function headersOf(headers: IncomingHttpHeaders): Headers {
  const result: Headers = {};
  for (const [key, value] of Object.entries(headers)) {
    if (value !== undefined)
      result[key.toLowerCase()] = Array.isArray(value)
        ? value.join(", ")
        : value;
  }
  return result;
}

export function mime(headers: Headers): string {
  return (headers["content-type"] ?? "").split(";")[0].trim().toLowerCase();
}

const boundary = "protocol-" + crypto.randomUUID();

function form(parts: Upload[]): Buffer {
  const chunks: Buffer[] = [];
  for (const part of parts) {
    const file =
      part.filename === undefined ? "" : `; filename="${part.filename}"`;
    const type = part.mime ? `Content-Type: ${part.mime}\r\n` : "";
    chunks.push(
      Buffer.from(
        `--${boundary}\r\nContent-Disposition: form-data; name="${part.name}"${file}\r\n${type}\r\n`,
      ),
      Buffer.from(part.value, part.binary ? "base64" : "utf8"),
      Buffer.from("\r\n"),
    );
  }
  chunks.push(Buffer.from(`--${boundary}--\r\n`));
  return Buffer.concat(chunks);
}

/** Retain duplicate part names and their order. A form converted to a map loses both. */
export function readForm(bytes: Buffer, type: string): Upload[] {
  const name = /(?:^|;)\s*boundary=(?:"([^"]+)"|([^\s;]+))/i.exec(type);
  if (!name) throw new Error("Missing multipart boundary");
  const marker = Buffer.from("--" + (name[1] || name[2]));
  const delimiter = Buffer.concat([Buffer.from("\r\n"), marker]);
  const items: Upload[] = [];
  let position = bytes.indexOf(marker);
  while (position >= 0) {
    position += marker.length;
    if (bytes.toString("latin1", position, position + 2) === "--") return items;
    if (bytes.toString("latin1", position, position + 2) !== "\r\n") break;
    const end = bytes.indexOf("\r\n\r\n", position + 2);
    if (end === -1) break;
    const block = text(bytes.subarray(position + 2, end));
    const disposition =
      /^Content-Disposition:\s*form-data;([^\r\n]*)/im.exec(block)?.[1] ?? "";
    const field = /(?:^|;)\s*name="([^"]*)"/i.exec(disposition)?.[1];
    const filename = /(?:^|;)\s*filename="([^"]*)"/i.exec(disposition)?.[1];
    const media = /^Content-Type:[ \t]*([^\r\n]+)/im.exec(block)?.[1].trim();
    if (field === undefined)
      throw new Error("Multipart part lacks a field name");
    position = bytes.indexOf(delimiter, end + 4);
    if (position < 0) break;
    const content = bytes.subarray(end + 4, position);
    const binary =
      filename !== undefined || !!media?.match(/^(image|audio|video)\//);
    items.push({
      name: field,
      value: binary ? content.toString("base64") : text(content),
      ...(binary ? { binary: true as const } : {}),
      ...(filename !== undefined ? { filename } : {}),
      ...(media ? { mime: media } : {}),
    });
    position += 2;
  }
  throw new Error("Incomplete multipart body");
}

export function requestBytes(
  request: Request,
  headers: Headers,
): Buffer | undefined {
  let bytes: Buffer;
  if (request.multipart) {
    headers["content-type"] ??= `multipart/form-data; boundary=${boundary}`;
    bytes = form(request.multipart);
  } else if (request.bytes !== undefined) {
    headers["content-type"] ??= "application/octet-stream";
    bytes = Buffer.from(request.bytes, "base64");
  } else if (request.raw !== undefined) {
    headers["content-type"] ??= "application/json";
    bytes = Buffer.from(request.raw);
  } else if (request.body !== undefined) {
    headers["content-type"] ??= "application/json";
    bytes = Buffer.from(JSON.stringify(request.body));
  } else return;
  if (request.encoding) {
    headers["content-encoding"] = request.encoding;
    bytes =
      request.encoding === "zstd"
        ? Buffer.from(Bun.zstdCompressSync(bytes))
        : gzipSync(bytes);
  }
  headers["content-length"] = String(bytes.byteLength);
  return bytes;
}

export function decode(bytes: Buffer, encoding: string | undefined): Buffer {
  switch (encoding?.toLowerCase()) {
    case "gzip":
    case "x-gzip":
      return gunzipSync(bytes);
    case "zstd":
      return Buffer.from(Bun.zstdDecompressSync(bytes));
    case "":
    case "identity":
    case undefined:
      return bytes;
    default:
      throw new Error(`Unsupported Content-Encoding ${encoding}`);
  }
}

export function responseBytes(reply: Reply): Buffer {
  if (reply.bytes !== undefined) return Buffer.from(reply.bytes, "base64");
  if (reply.raw !== undefined) return Buffer.from(reply.raw);
  return reply.body === undefined
    ? Buffer.alloc(0)
    : Buffer.from(JSON.stringify(reply.body));
}

export function sseFrame(frame: Frame, multiline: boolean): string {
  const newline = multiline ? "\r\n" : "\n";
  if (frame.comment !== undefined)
    return ":" + frame.comment + newline + newline;
  const fields: string[] = [];
  if (frame.id !== undefined) fields.push("id: " + frame.id);
  if (frame.event) fields.push("event: " + frame.event);
  const payload =
    typeof frame.data === "string"
      ? frame.data
      : JSON.stringify(frame.data, null, multiline ? 1 : 0);
  for (const line of payload.split(/\r\n|\n|\r/)) fields.push("data: " + line);
  return fields.join(newline) + newline + newline;
}

export function streamBytes(feed: Feed, portion?: "head" | "tail"): Buffer {
  if (feed.mode === "ws")
    throw new Error("Socket frames require an upgraded stream");
  if (feed.mode === "array") {
    const start = portion === "tail" ? "" : "[";
    const end = portion === "head" ? "," : feed.disconnect ? "" : "]";
    return Buffer.from(
      start + feed.frames.map((f) => JSON.stringify(f.data)).join(",") + end,
    );
  }
  return Buffer.from(
    feed.frames
      .map((f, i) => sseFrame(f, !!feed.fragment && i % 2 === 0))
      .join(""),
  );
}

export function fragments(bytes: Buffer): Buffer[] {
  const unicode = bytes.findIndex((b) => b >= 0xc2 && b <= 0xf4);
  const cr = bytes.indexOf("\r\n");
  const offsets = new Set([
    1,
    4,
    13,
    27,
    cr + 1,
    unicode + 1,
    bytes.length - 2,
    bytes.length,
  ]);
  const pieces: Buffer[] = [];
  let start = 0;
  for (const end of [...offsets].sort((a, b) => a - b)) {
    if (end <= start || end > bytes.length) continue;
    pieces.push(bytes.subarray(start, end));
    start = end;
  }
  return pieces;
}

type Emit = (frame: Frame) => void;

/** Frame SSE independently of HTTP chunks. Only a blank line dispatches an event. */
export class SseReader {
  private line = "";
  private previousCR = false;
  private event?: string;
  private id?: string;
  private data: string[] = [];
  private decoder = new TextDecoder("utf-8", { fatal: true });
  constructor(private readonly emit: Emit) {}

  push(chunk: Uint8Array) {
    this.consume(this.decoder.decode(chunk, { stream: true }));
  }

  end() {
    this.consume(this.decoder.decode());
    if (this.line || this.data.length || this.event)
      throw new Error("SSE ended inside an event");
  }

  private consume(input: string) {
    let start = 0;
    for (let i = 0; i < input.length; i++) {
      const ch = input[i];
      const skip = this.previousCR && ch === "\n";
      this.previousCR = ch === "\r";
      if (ch !== "\r" && ch !== "\n") continue;
      if (!skip) this.field(this.line + input.slice(start, i));
      this.line = "";
      start = i + 1;
    }
    this.line += input.slice(start);
  }

  private field(line: string) {
    if (line.startsWith(":")) {
      this.emit({ data: null, comment: line.slice(1) });
      return;
    }
    if (line) {
      const colon = line.indexOf(":");
      const name = colon < 0 ? line : line.slice(0, colon);
      const value = colon < 0 ? "" : line.slice(colon + 1).replace(/^ /, "");
      if (name === "event") this.event = value || undefined;
      if (name === "id" && !value.includes("\0")) this.id = value;
      if (name === "data") this.data.push(value);
      return;
    }
    if (this.data.length) {
      const payload = this.data.join("\n");
      const raw =
        this.event === "output" || payload === "[DONE]" || payload === "";
      this.emit({
        data: raw ? payload : JSON.parse(payload),
        ...(this.event ? { event: this.event } : {}),
        ...(this.id !== undefined ? { id: this.id } : {}),
      });
    }
    this.event = undefined;
    this.id = undefined;
    this.data = [];
  }
}

/** A complete top-level object is readable before the next comma or the array terminator. */
export class ArrayReader {
  private stage: "start" | "first" | "next" | "object" | "separator" | "done" =
    "start";
  private depth = 0;
  private quoted = false;
  private escape = false;
  private partial = "";
  private decoder = new TextDecoder("utf-8", { fatal: true });
  constructor(private readonly emit: Emit) {}

  push(chunk: Uint8Array) {
    this.consume(this.decoder.decode(chunk, { stream: true }));
  }

  end() {
    this.consume(this.decoder.decode());
    if (this.stage !== "done")
      throw new Error("Incomplete streamed JSON array");
  }

  private consume(input: string) {
    let start = 0;
    for (let i = 0; i < input.length; i++) {
      const ch = input[i];
      if (this.stage !== "object") {
        if (ch === " " || ch === "\t" || ch === "\r" || ch === "\n") continue;
        if (this.stage === "start" && ch === "[") this.stage = "first";
        else if (
          (this.stage === "first" || this.stage === "separator") &&
          ch === "]"
        )
          this.stage = "done";
        else if (this.stage === "separator" && ch === ",") this.stage = "next";
        else if (
          (this.stage === "first" || this.stage === "next") &&
          ch === "{"
        ) {
          this.stage = "object";
          start = i;
          this.depth = 1;
        } else throw new Error(`Invalid streamed JSON array at ${this.stage}`);
        continue;
      }
      if (this.escape) this.escape = false;
      else if (this.quoted && ch === "\\") this.escape = true;
      else if (ch === '"') this.quoted = !this.quoted;
      else if (!this.quoted && (ch === "{" || ch === "[")) this.depth++;
      else if (
        !this.quoted &&
        (ch === "}" || ch === "]") &&
        --this.depth === 0
      ) {
        this.emit({
          data: JSON.parse(this.partial + input.slice(start, i + 1)),
        });
        this.partial = "";
        this.stage = "separator";
      }
    }
    if (this.stage === "object") this.partial += input.slice(start);
  }
}

/** Compare decimal values before binary64 conversion. A string and a number can never share a tag. */
export function numericJSON(text: string) {
  const numbers =
    /"(?:[^"\\]|\\.)*"|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/g;
  const safe = text.replace(numbers, (value) => {
    if (value.startsWith('"')) return JSON.stringify("s:" + JSON.parse(value));
    const [mantissa, exponent = "0"] = value.toLowerCase().split("e");
    const [integral, fractional = ""] = mantissa.replace(/^-/, "").split(".");
    const digits = (integral + fractional).replace(/^0+/, "");
    if (!digits) return '"n:0"';
    const significand = digits.replace(/0+$/, "");
    const power =
      BigInt(exponent) +
      BigInt(digits.length - significand.length - fractional.length);
    return JSON.stringify(
      "n:" + (value.startsWith("-") ? "-" : "") + significand + "e" + power,
    );
  });
  return JSON.parse(safe) as unknown;
}
