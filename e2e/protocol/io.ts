import {
  Agent,
  request as httpRequest,
  type ClientRequest,
  type IncomingMessage,
} from "node:http";
import { WebSocket, type RawData } from "ws";
import type { Frame, Headers, Request, Streaming } from "./contract";
import type { Credentials } from "./gateway";
import { headerMap } from "./match";
import { laneOf } from "./output";
export { laneOf };
import { ArrayReader, headersOf, mime, requestBytes, SseReader } from "./wire";

/** Wake readers on network activity without polling or extending a deadline on heartbeats. */
export class Activity {
  private listeners = new Set<() => void>();

  changed() {
    for (const listener of [...this.listeners]) listener();
  }

  async until(predicate: () => boolean, ms: number): Promise<boolean> {
    if (predicate()) return true;
    return new Promise((resolve) => {
      const finish = (value: boolean) => {
        clearTimeout(timer);
        this.listeners.delete(test);
        resolve(value);
      };
      const test = () => {
        if (predicate()) finish(true);
      };
      const timer = setTimeout(() => finish(false), ms);
      this.listeners.add(test);
    });
  }
}

export interface Sample {
  frame: Frame;
  bytes?: number;
  at: number;
}

export class ReplyBuffer {
  readonly chunks: Buffer[] = [];
  readonly samples: Sample[] = [];
  headers: Headers = {};
  status = 0;
  mode?: Streaming;
  ended = false;
  interrupted = false;
  malformed?: string;
  problem?: string;

  constructor(readonly activity: Activity) {}

  push(frame: Frame, bytes?: number) {
    this.samples.push({ frame, bytes, at: performance.now() });
    this.activity.changed();
  }

  finish(interrupted = false, error?: string) {
    if (this.ended) return;
    this.ended = true;
    this.interrupted = interrupted;
    this.problem ??= error;
    this.activity.changed();
  }

  attach(response: IncomingMessage, parseArray: boolean) {
    this.headers = headersOf(response.headers);
    this.status = response.statusCode ?? 0;
    const type = mime(this.headers);
    const emit = (event: Frame) => this.push(event);
    let reader: SseReader | ArrayReader | undefined;
    if (type === "text/event-stream") {
      this.mode = "sse";
      reader = new SseReader(emit);
    } else if (parseArray && type === "application/json" && this.status < 400) {
      this.mode = "array";
      reader = new ArrayReader(emit);
    }
    response.on("data", (chunk: Buffer) => {
      if (!reader) this.chunks.push(chunk);
      else if (!this.problem) {
        try {
          reader.push(chunk);
        } catch (error) {
          this.malformed = this.problem = String(error);
          this.activity.changed();
        }
      }
    });
    response.on("aborted", () => this.finish(true, "Connection aborted"));
    response.on("error", (error) => this.finish(true, error.message));
    response.on("end", () => {
      if (response.complete) {
        try {
          reader?.end();
        } catch (error) {
          this.malformed = this.problem = String(error);
        }
      }
      this.finish(!response.complete);
    });
  }
}

export function endpoint(
  origin: string,
  request: Request,
  credential: string,
): { url: URL; headers: Headers } {
  const url = new URL(request.path, origin);
  if (url.origin !== origin || !request.path.startsWith("/"))
    throw new Error("Fixture paths must be local");
  const headers = headerMap(request.headers);
  switch (request.auth ?? "bearer") {
    case "bearer":
      headers.authorization = "Bearer " + credential;
      break;
    case "key":
    case "access_token":
      url.searchParams.set(request.auth!, credential);
      break;
    case "auth_token":
      url.searchParams.set("auth_token", "auth_tokens/" + credential);
      break;
    case "none":
      break;
    default:
      headers[request.auth!] = credential;
  }
  return { url, headers };
}

const socketBytes = (raw: RawData) =>
  Array.isArray(raw)
    ? Buffer.concat(raw)
    : raw instanceof ArrayBuffer
      ? Buffer.from(raw)
      : raw;

/** Maintain a distinct unread queue for each downstream lane. */
export class Peer {
  readonly lanes = new Map<string, ReplyBuffer>();
  readonly pongs = new Set<string>();
  headers: Headers = {};
  status = 101;
  code?: number;
  reason?: string;
  problem?: string;
  malformed?: string;

  constructor(
    readonly socket: WebSocket,
    readonly activity: Activity,
    onFrame?: (frame: Frame, raw: Buffer) => void,
  ) {
    socket.on("error", (error) => {
      this.problem = error.message;
      this.activity.changed();
    });
    socket.on("close", (code, reason) => {
      this.code = code;
      this.reason = reason.toString();
      for (const queue of this.lanes.values())
        queue.finish(code === 1006, this.problem);
      activity.changed();
    });
    socket.on("pong", (bytes) => {
      this.pongs.add(bytes.toString());
      activity.changed();
    });
    socket.on("message", (raw, binary) => {
      try {
        const bytes = socketBytes(raw);
        if (binary) {
          const frame: Frame = { data: bytes.toString("base64"), binary: true };
          if (onFrame) onFrame(frame, bytes);
          else this.lane("").push(frame, bytes.length);
          return;
        }
        const data = JSON.parse(
          new TextDecoder("utf8", { fatal: true }).decode(bytes),
        );
        if (onFrame) onFrame({ data }, bytes);
        else this.lane(laneOf(data)).push({ data }, bytes.length);
      } catch (error) {
        this.malformed = this.problem = String(error);
        activity.changed();
      }
    });
  }

  lane(id: string) {
    let queue = this.lanes.get(id);
    if (!queue) {
      queue = new ReplyBuffer(this.activity);
      queue.headers = this.headers;
      queue.status = this.status;
      queue.mode = "ws";
      this.lanes.set(id, queue);
      if (this.code !== undefined)
        queue.finish(this.code === 1006, this.problem);
    }
    return queue;
  }

  async send(payload: unknown, offsets: number[] = [], raw?: string) {
    const bytes = Buffer.from(raw ?? JSON.stringify(payload));
    let start = 0;
    for (const stop of [...offsets, bytes.length]) {
      if (stop <= start || stop > bytes.length)
        throw new Error("Invalid WS fragment boundary");
      await new Promise<void>((resolve, reject) => {
        this.socket.send(
          bytes.subarray(start, stop),
          { binary: false, fin: stop === bytes.length },
          (error) => (error ? reject(error) : resolve()),
        );
      });
      start = stop;
    }
  }

  async sendBinary(bytes: Buffer) {
    await new Promise<void>((resolve, reject) => {
      this.socket.send(bytes, { binary: true }, (error) =>
        error ? reject(error) : resolve(),
      );
    });
  }

  async ping(timeout: number, allowClose = false) {
    const token = crypto.randomUUID();
    this.socket.ping(token);
    return this.activity.until(
      () => this.pongs.has(token) || (allowClose && this.code !== undefined),
      timeout,
    );
  }
}

const defaultHttpAgent = new Agent({
  keepAlive: true,
  maxSockets: 128,
  maxFreeSockets: 32,
});

export class Clients {
  readonly peers = new Map<string, Peer>();
  readonly buffers = new Map<string, ReplyBuffer>();
  private readonly requests = new Set<ClientRequest>();

  constructor(
    private readonly credentials: Credentials,
    private readonly activity: Activity,
    private readonly timeout: number,
    private readonly httpAgent: Agent = defaultHttpAgent,
  ) {}

  async send(key: string, spec: Request, array: boolean) {
    const { url, headers } = endpoint(
      this.credentials.origin,
      spec,
      this.credentials.keys[spec.clientKey ?? 0],
    );
    if (this.buffers.has(key)) throw new Error(`Duplicate client key ${key}`);
    if (spec.socket) {
      let peer = this.peers.get(spec.socket);
      if (!peer) {
        url.protocol = "ws:";
        const socket = new WebSocket(url, {
          headers,
          handshakeTimeout: this.timeout,
          followRedirects: false,
          maxPayload: 256 << 20,
          perMessageDeflate: true,
        });
        peer = new Peer(socket, this.activity);
        this.peers.set(spec.socket, peer);
        const opened = await new Promise<boolean>((resolve, reject) => {
          socket.once("upgrade", (response) => {
            peer!.headers = headersOf(response.headers);
            peer!.status = response.statusCode ?? 0;
          });
          socket.once("open", () => resolve(true));
          socket.once("error", reject);
          socket.once("unexpected-response", (req, response) => {
            this.requests.add(req);
            const refusal = new ReplyBuffer(this.activity);
            this.buffers.set(key, refusal);
            refusal.attach(response, false);
            this.peers.delete(spec.socket!);
            response.once("close", () => {
              this.requests.delete(req);
              socket.terminate();
            });
            resolve(false);
          });
        });
        if (!opened) return;
      }
      this.buffers.set(key, peer.lane(spec.lane ?? laneOf(spec.body)));
      if (spec.bytes !== undefined)
        await peer.sendBinary(Buffer.from(spec.bytes, "base64"));
      else await peer.send(spec.body, spec.fragments, spec.raw);
      return;
    }
    const output = new ReplyBuffer(this.activity);
    this.buffers.set(key, output);
    const bytes = requestBytes(spec, headers);
    headers["accept-encoding"] ??= "identity";
    const req = httpRequest(
      url,
      {
        method: spec.method ?? "POST",
        headers,
        agent: this.httpAgent,
        maxHeaderSize: 128 << 10,
      },
      (response) => output.attach(response, array),
    );
    this.requests.add(req);
    req.on("error", (error) => output.finish(true, error.message));
    req.on("close", () => this.requests.delete(req));
    req.end(bytes);
  }

  stop() {
    for (const request of this.requests) request.destroy();
    for (const peer of this.peers.values()) peer.socket.terminate();
  }
}
