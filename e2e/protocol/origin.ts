import {
  createServer,
  type IncomingMessage,
  type ServerResponse,
} from "node:http";
import type { Socket } from "node:net";
import { STATUS_CODES } from "node:http";
import { WebSocketServer } from "ws";
import type { Headers, Reply, Request, Specimen, Step } from "./contract";
import { listen, providerKey } from "./gateway";
import { isTerminal, object } from "./output";
import { Activity, endpoint, laneOf, Peer } from "./io";
import { Comparison, headerMap, localize } from "./match";
import { normalizeRequestBody } from "./normalize";
import {
  decode,
  fragments,
  headersOf,
  mime,
  numericJSON,
  readForm,
  responseBytes,
  streamBytes,
} from "./wire";

interface Incoming {
  arrived?: number;
  http: IncomingMessage;
  response?: ServerResponse;
  peer?: Peer;
  body?: unknown;
  bytes?: Buffer;
  binary?: boolean;
}

function sortedQuery(url: URL) {
  url.searchParams.sort();
  return [...url.searchParams];
}

function httpReplyHeaders(reply: Reply): Headers {
  const headers = headerMap(reply.headers);
  headers["content-type"] ??=
    reply.feed?.mode === "sse" ? "text/event-stream" : "application/json";
  if (reply.feed) headers["cache-control"] ??= "no-cache";
  return headers;
}

export class OriginHost {
  readonly server = createServer({ maxHeaderSize: 128 << 10 });
  port = 0;
  private active?: Origin;

  constructor() {
    this.server.on("request", (http, response) => {
      if (this.active) this.active.handleHttp(http, response);
      else {
        response.writeHead(503, { connection: "close" });
        response.end();
      }
    });
    this.server.on("upgrade", (http, socket, head) => {
      if (this.active) this.active.handleUpgrade(http, socket as Socket, head);
      else socket.destroy();
    });
  }

  async start() {
    this.port = await listen(this.server);
    return this.port;
  }

  attach(origin: Origin) {
    this.active = origin;
  }

  detach(origin: Origin) {
    if (this.active === origin) this.active = undefined;
  }

  close() {
    this.active = undefined;
    this.server.close();
  }
}

export class Origin {
  readonly peers = new Map<string, Peer>();
  readonly incoming: Incoming[] = [];
  readonly assigned = new Map<string, Incoming>();
  private readonly sockets = new Set<Socket>();
  private order = 0;
  private readonly released = new Map<string, number>();
  private readonly requiresTerminal = new Set<string>();
  private readonly reading = new Set<IncomingMessage>();
  private readonly socketPeers = new Set<Peer>();
  private readonly upgradeHeaders: Headers[] = [];
  private readonly rejected: Extract<Step, { op: "reject-upgrade" }>[] = [];
  private readonly ownServer?: ReturnType<typeof createServer>;
  private readonly host?: OriginHost;
  private readonly ws = new WebSocketServer({
    noServer: true,
    maxPayload: 256 << 20,
    perMessageDeflate: true,
  });
  private readonly provider: string;
  private readonly expectedHttp: number;
  private origin = "";
  private stopped = false;

  constructor(
    readonly activity: Activity,
    private readonly compare: Comparison,
    plan: Specimen,
    host?: OriginHost,
  ) {
    this.host = host;
    this.provider = plan.target.provider;
    this.expectedHttp = plan.steps.filter(
      (s) => s.op === "inspect" && !s.upstream.socket,
    ).length;
    const seen = new Set<string>();
    for (const step of plan.steps) {
      if (step.op === "inspect" && step.afterRelease)
        this.requiresTerminal.add(step.afterRelease);
      if (
        step.op !== "inspect" ||
        !step.upstream.socket ||
        seen.has(step.upstream.socket)
      )
        continue;
      seen.add(step.upstream.socket);
      const first = plan.steps.find(
        (s) => s.op === "offer" && s.key === step.key,
      );
      this.upgradeHeaders.push(
        first?.op === "offer" ? (first.reply.headers ?? {}) : {},
      );
    }
    this.ws.on("headers", (lines) => {
      for (const [key, value] of Object.entries(
        localize(this.upgradeHeaders.shift() ?? {}, this.origin),
      ))
        lines.push(`${key}: ${value}`);
    });
    this.ws.on("error", (error) => this.failed(error));
    if (!host) {
      const server = createServer({ maxHeaderSize: 128 << 10 });
      this.ownServer = server;
      server.on("connection", (socket) => {
        this.sockets.add(socket);
        socket.on("close", () => this.sockets.delete(socket));
      });
      server.on("request", (http, response) => this.handleHttp(http, response));
      server.on("upgrade", (http, socket, head) =>
        this.handleUpgrade(http, socket as Socket, head),
      );
    }
  }

  handleHttp(http: IncomingMessage, response: ServerResponse) {
    const arrived = ++this.order;
    this.reading.add(http);
    this.activity.changed();
    response.on("error", (error) => this.failed(error));
    const data: Buffer[] = [];
    http.on("data", (bytes: Buffer) => data.push(bytes));
    http.on("error", (error) => this.failed(error));
    http.on("end", () => {
      this.reading.delete(http);
      this.incoming.push({
        http,
        arrived,
        response,
        bytes: Buffer.concat(data),
      });
      if (this.expectedHttp === 0 && !response.writableEnded) {
        response.writeHead(502, {
          "content-type": "application/json",
          connection: "close",
        });
        response.end('{"error":{"message":"Unexpected upstream request"}}');
      }
      this.activity.changed();
    });
  }

  handleUpgrade(http: IncomingMessage, socket: Socket, head: Buffer) {
    this.sockets.add(socket);
    socket.on("close", () => this.sockets.delete(socket));
    socket.on("error", (error) => this.failed(error));
    const rejection = this.rejected.shift();
    if (rejection) {
      this.checkRequest(rejection.key, rejection.request, { http }, true);
      const reply = rejection.reply;
      const status = reply.status ?? 426;
      const body = responseBytes(reply);
      const lines = Object.entries(httpReplyHeaders(reply)).map(
        ([k, v]) => `${k}: ${v}`,
      );
      socket.end(
        Buffer.concat([
          Buffer.from(
            [
              `HTTP/1.1 ${status} ${STATUS_CODES[status]}`,
              ...lines,
              "Connection: close",
              `Content-Length: ${body.length}`,
              "",
              "",
            ].join("\r\n"),
          ),
          body,
        ]),
      );
      this.activity.changed();
      return;
    }
    this.ws.handleUpgrade(http, socket, head, (ws) => {
      const peer = new Peer(ws, this.activity, (frame, bytes) => {
        this.incoming.push({
          http,
          peer,
          arrived: ++this.order,
          body: frame.data,
          bytes,
          binary: frame.binary,
        });
        this.activity.changed();
      });
      this.socketPeers.add(peer);
    });
  }

  async start() {
    if (this.host) {
      if (!this.host.port) await this.host.start();
      this.host.attach(this);
      this.origin = `http://127.0.0.1:${this.host.port}`;
      return this.host.port;
    }
    const port = await listen(this.ownServer!);
    this.origin = `http://127.0.0.1:${port}`;
    return port;
  }

  reject(step: Extract<Step, { op: "reject-upgrade" }>) {
    this.rejected.push(step);
  }

  private failed(error: Error) {
    if (!this.stopped)
      this.compare.issue("request", "upstream.connection", error.message);
    this.activity.changed();
  }

  bind(key: string, socket: string) {
    const peer = this.peers.get(socket);
    const entry = [...this.assigned.values()].find(
      (item) => peer && item.peer === peer,
    );
    if (!entry) throw new Error("Unknown push socket " + socket);
    this.assigned.set(key, entry);
  }

  /** Independent lanes may arrive in either order. Preserve FIFO within a bound lane. */
  private find(socket?: string, lane?: string) {
    const bound = socket && this.peers.get(socket);
    return this.incoming.findIndex((entry) => {
      if (!socket && entry.peer) return false;
      if (socket && !entry.peer) return false;
      if (bound && bound !== entry.peer) return false;
      if (
        socket &&
        !bound &&
        entry.peer &&
        [...this.peers.values()].includes(entry.peer)
      )
        return false;
      return lane === undefined || laneOf(entry.body) === lane;
    });
  }

  has(socket?: string, lane?: string) {
    return this.find(socket, lane) !== -1;
  }

  started(socket?: string, lane?: string) {
    return (
      (!socket && lane === undefined && this.reading.size > 0) ||
      this.has(socket, lane)
    );
  }

  inspect(key: string, expected: Request, afterRelease?: string) {
    const offset = expected.socket
      ? this.find(expected.socket, expected.lane ?? laneOf(expected.body))
      : this.find();
    // A wrong lane still needs a useful request diff after its wait expires.
    const [entry] = this.incoming.splice(Math.max(0, offset), 1);
    if (!entry) throw new Error(`Missing provider request for ${key}`);
    if (this.assigned.has(key))
      throw new Error(`Duplicate provider key ${key}`);
    this.assigned.set(key, entry);
    const path = key + ".upstream";
    if (afterRelease) {
      const barrier = this.released.get(afterRelease);
      if (!barrier || !entry.arrived || entry.arrived <= barrier)
        this.compare.issue(
          "sequence",
          path + ".arrival",
          "Provider request began before " +
            afterRelease +
            " released its terminal frame",
        );
    }
    this.compare.compare(
      "request",
      path + ".transport",
      expected.socket ? "ws" : "http",
      entry.peer ? "ws" : "http",
    );
    if (entry.peer && expected.socket) {
      const prior = this.peers.get(expected.socket);
      if (prior && prior !== entry.peer)
        this.compare.issue(
          "sequence",
          path + ".socket",
          `Expected reuse of socket ${expected.socket}`,
        );
      if (!prior && [...this.peers.values()].includes(entry.peer))
        this.compare.issue(
          "sequence",
          path + ".socket",
          "Expected an independent provider connection",
        );
      this.peers.set(expected.socket, entry.peer);
    }
    this.checkRequest(key, expected, entry, false);
  }

  private checkRequest(
    key: string,
    spec: Request,
    actual: Incoming,
    upgrade: boolean,
  ) {
    const path = `${key}.upstream`;
    const got = headersOf(actual.http.headers);
    const url = new URL(actual.http.url ?? "/", this.origin);
    const expected = endpoint(this.origin, spec, providerKey);
    if (url.origin !== this.origin || got.host !== new URL(this.origin).host)
      this.compare.issue(
        "request",
        path + ".authority",
        "Request did not address the selected fixture origin",
      );
    this.compare.compare(
      "request",
      path + ".method",
      spec.socket || upgrade ? "GET" : (spec.method ?? "POST"),
      actual.http.method,
    );
    this.compare.compare(
      "request",
      path + ".path",
      expected.url.pathname,
      url.pathname,
    );
    this.compare.compare(
      "request",
      path + ".query",
      sortedQuery(expected.url),
      sortedQuery(url),
    );
    const authHeaders = { ...expected.headers };
    const dualKeyAuth =
      this.provider === "messages" &&
      (spec.auth === undefined ||
        spec.auth === "bearer" ||
        spec.auth === "x-api-key") &&
      ("x-api-key" in expected.headers ||
        "authorization" in expected.headers) &&
      (got["x-api-key"] === providerKey ||
        got["authorization"] === `Bearer ${providerKey}`);
    if (dualKeyAuth) {
      delete authHeaders["x-api-key"];
      delete authHeaders["authorization"];
    }
    this.compare.headers(
      "request",
      path + ".headers",
      authHeaders,
      got,
      spec.absentHeaders,
    );
    for (const header of [
      "authorization",
      "api-key",
      "x-api-key",
      "x-goog-api-key",
      "cookie",
      "proxy-authorization",
    ]) {
      if (!got[header] || header in expected.headers) continue;
      if (
        dualKeyAuth &&
        (header === "x-api-key" || header === "authorization") &&
        (got[header] === providerKey || got[header] === `Bearer ${providerKey}`)
      ) {
        continue;
      }
      this.compare.issue(
        "request",
        path + ".headers." + header,
        "Unexpected credential header",
      );
    }
    if (upgrade) return;
    if (actual.peer) this.checkFrame(path, spec, actual);
    else this.checkHttpBody(path, spec, actual, got);
  }

  private checkFrame(path: string, spec: Request, actual: Incoming) {
    if (
      spec.minMessageBytes &&
      (actual.bytes?.length ?? 0) < spec.minMessageBytes
    )
      this.compare.issue(
        "request",
        path + ".bytes",
        "The upstream size probe did not reach the scripted threshold",
      );
    if (
      spec.maxMessageBytes &&
      (actual.bytes?.length ?? Infinity) > spec.maxMessageBytes
    )
      this.compare.issue(
        "request",
        path + ".bytes",
        "WebSocket message exceeds the provider limit",
      );
    if (spec.bytes !== undefined) {
      if (!actual.binary)
        this.compare.issue(
          "request",
          path + ".frame",
          "Expected a binary WebSocket frame",
        );
      this.compare.compare(
        "request",
        path + ".bytes",
        spec.bytes,
        actual.bytes?.toString("base64"),
      );
    } else if (actual.binary) {
      this.compare.issue(
        "request",
        path + ".frame",
        "Expected a text WebSocket frame, received binary",
      );
    } else if (spec.numericJSON && spec.raw !== undefined && actual.bytes) {
      this.compare.compare(
        "request",
        path + ".frame",
        numericJSON(spec.raw),
        numericJSON(actual.bytes.toString("utf8")),
      );
    } else
      this.compare.compare(
        "request",
        path + ".frame",
        spec.body,
        normalizeRequestBody(spec.body, actual.body),
      );
  }

  private checkHttpBody(
    path: string,
    spec: Request,
    actual: Incoming,
    got: Headers,
  ) {
    try {
      // Explicit wire bytes can represent intentionally damaged or unsupported encodings.
      const bytes =
        spec.bytes !== undefined && !spec.encoding
          ? actual.bytes!
          : decode(actual.bytes!, got["content-encoding"]);
      if (spec.encoding)
        this.compare.compare(
          "request",
          path + ".encoding",
          spec.encoding,
          got["content-encoding"],
        );
      if (spec.multipart) {
        this.compare.compare(
          "request",
          path + ".mime",
          "multipart/form-data",
          mime(got),
        );
        this.compare.compare(
          "request",
          path + ".parts",
          spec.multipart,
          readForm(bytes, got["content-type"] ?? ""),
        );
      } else if (spec.bytes !== undefined) {
        this.compare.compare(
          "request",
          path + ".bytes",
          spec.bytes,
          bytes.toString("base64"),
        );
      } else if (spec.raw !== undefined && spec.numericJSON) {
        this.compare.compare(
          "request",
          path + ".mime",
          "application/json",
          mime(got),
        );
        this.compare.compare(
          "request",
          path + ".body",
          numericJSON(spec.raw),
          numericJSON(new TextDecoder("utf8", { fatal: true }).decode(bytes)),
        );
      } else if (spec.raw !== undefined) {
        this.compare.compare(
          "request",
          path + ".body",
          spec.raw,
          bytes.toString(),
        );
      } else if (spec.body !== undefined) {
        this.compare.compare(
          "request",
          path + ".mime",
          "application/json",
          mime(got),
        );
        const body = JSON.parse(
          new TextDecoder("utf-8", { fatal: true }).decode(bytes),
        );
        const expected =
          this.provider === "chat_completion" &&
          object(spec.body).stream === true
            ? this.chatStreamRequest(path, object(spec.body), body)
            : spec.body;
        this.compare.compare(
          "request",
          path + ".body",
          expected,
          normalizeRequestBody(expected, body),
        );
      } else if (bytes.byteLength)
        this.compare.issue(
          "request",
          path + ".body",
          "Unexpected request body",
        );
    } catch (error) {
      this.compare.issue("request", path + ".body", String(error));
    }
  }

  private chatStreamRequest(
    path: string,
    expected: Record<string, unknown>,
    body: unknown,
  ) {
    // The fixture Channel has no capability override. Collection is mandatory
    // even when the client does not want a downstream usage chunk.
    const options = object(object(body).stream_options);
    this.compare.compare(
      "billing",
      path + ".body.stream_options.include_usage",
      true,
      options.include_usage,
    );
    return {
      ...expected,
      stream_options: {
        ...object(expected.stream_options),
        include_usage: true,
      },
    };
  }

  async publish(key: string, reply: Reply, portion?: "head" | "tail") {
    const entry = this.assigned.get(key);
    if (!entry) throw new Error(`No provider connection for ${key}`);
    // A tail can begin with more content. Queued work must wait for the terminal frame itself.
    const barrier = portion !== "head" && this.requiresTerminal.has(key);
    const boundary =
      barrier && reply.feed ? reply.feed.frames.findIndex(isTerminal) : -1;
    const mark = () => {
      if (barrier) this.released.set(key, ++this.order);
    };
    if (barrier && !reply.feed) mark();
    if (barrier && reply.feed && boundary === -1)
      throw new Error("Missing terminal frame for " + key);
    if (entry.peer) {
      if (reply.feed?.mode !== "ws")
        throw new Error("HTTP reply assigned to a socket");
      for (const [index, frame] of reply.feed.frames.entries()) {
        if (index === boundary) {
          await this.activity.until(() => false, 90);
          mark();
        }
        if (frame.binary)
          await entry.peer.sendBinary(
            Buffer.from(String(frame.data), "base64"),
          );
        else
          await entry.peer.send(frame.data, reply.feed.fragment ? [1, 3] : []);
      }
      if (reply.feed.disconnect) entry.peer.socket.terminate();
      return;
    }
    const res = entry.response!;
    if (res.destroyed)
      throw new Error(
        `Provider HTTP connection closed before ${key} could finish`,
      );
    if (portion !== "tail")
      res.writeHead(reply.status ?? 200, httpReplyHeaders(reply));
    if (!reply.feed) {
      res.end(responseBytes(reply));
      return;
    }
    const bytes = streamBytes(reply.feed, portion);
    const write = async (part: Buffer) => {
      if (part.length === 0) return;
      await new Promise<void>((resolve, reject) => {
        const finish = (error?: Error | null) => {
          res.off("close", closed);
          res.off("error", finish);
          if (error) reject(error);
          else resolve();
        };
        const closed = () =>
          finish(new Error(`Provider connection closed while writing ${key}`));
        res.once("close", closed);
        res.once("error", finish);
        if (res.destroyed) closed();
        else res.write(part, finish);
      });
    };
    const send = async (value: Buffer) => {
      for (const part of reply.feed?.fragment ? fragments(value) : [value])
        await write(part);
    };
    if (barrier) {
      const frames = reply.feed.frames.slice(0, boundary);
      const prefixBytes = streamBytes({ ...reply.feed, frames }, "head");
      const offset = boundary
        ? prefixBytes.length -
          (portion === "tail" && reply.feed.mode === "array" ? 1 : 0)
        : 0;
      await send(bytes.subarray(0, offset));
      await this.activity.until(() => false, 90);
      mark();
      await send(bytes.subarray(offset));
    } else await send(bytes);
    if (reply.feed.disconnect) res.socket?.end() ?? res.destroy();
    else if (portion !== "head") res.end();
  }

  verify() {
    if (this.reading.size)
      this.compare.issue(
        "sequence",
        "upstream.http",
        "Unexpected incomplete HTTP request",
      );
    for (const peer of this.socketPeers) {
      if (![...this.peers.values()].includes(peer))
        this.compare.issue(
          "sequence",
          "upstream.ws",
          "Unexpected WebSocket connection",
        );
    }
    if (this.incoming.length)
      this.compare.issue(
        "sequence",
        "upstream.extra",
        `${this.incoming.length} unexpected requests or frames`,
      );
    if (this.rejected.length)
      this.compare.issue(
        "sequence",
        "upstream.upgrade",
        "Expected a WebSocket upgrade attempt",
      );
    for (const peer of this.socketPeers) {
      if (peer.problem)
        this.compare.issue("stream", "upstream.ws", peer.problem);
    }
  }

  close() {
    this.stopped = true;
    this.host?.detach(this);
    for (const entry of [...this.incoming, ...this.assigned.values()]) {
      if (
        entry.response &&
        !entry.response.writableEnded &&
        !entry.response.destroyed
      ) {
        entry.response.destroy();
      }
    }
    for (const peer of this.socketPeers) peer.socket.terminate();
    this.ws.close();
    this.ownServer?.close();
    for (const socket of this.sockets) socket.destroy();
  }
}
