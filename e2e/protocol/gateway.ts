import { createServer, connect } from "node:net";
import type { Server, Socket } from "node:net";
import { mkdir, mkdtemp, rm } from "node:fs/promises";
import { resolve, join } from "node:path";
import type { Subprocess } from "bun";
import type { Obj, Target } from "./contract";
import { object } from "./output";

export const root = resolve(import.meta.dir, "../..");
export const artifacts = join(root, "artifacts", "protocol");
export const providerKey = "sk-protocol-fixture-upstream-0000000000000";
const loopback = "127.0.0.1";

export function listen(server: Server): Promise<number> {
  return new Promise((resolvePort, reject) => {
    server.once("error", reject);
    server.listen(0, loopback, () => {
      server.off("error", reject);
      const address = server.address();
      if (!address || typeof address === "string")
        reject(new Error("Expected a TCP address"));
      else resolvePort(address.port);
    });
  });
}

/**
 * Block background pricing and discovery from the first boot. Never resolve or connect
 * to any host in a request. The only possible destination is the current mock's port.
 */
class LoopbackProxy {
  public destination?: number;
  blocked = 0;
  private readonly sockets = new Set<Socket>();
  readonly server = createServer((client) => {
    this.track(client);
    let first = Buffer.alloc(0);
    const read = (chunk: Buffer) => {
      first = Buffer.concat([first, chunk]);
      const end = first.indexOf("\r\n\r\n");
      if (end < 0 && first.length < 65536) return;
      client.off("data", read);
      client.pause();
      const firstLine = first.toString("latin1", 0, first.indexOf("\r\n"));
      const [method, target, version] = firstLine.split(" ");
      const port = this.destination;
      const authority = `${loopback}:${port}`;
      const tunnel = method === "CONNECT";
      const local = tunnel
        ? target === authority
        : target?.startsWith(`http://${authority}/`);
      if (end < 0 || !port || !local) {
        if (port) this.blocked++;
        client.end(
          "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return;
      }
      const mock = connect(port, loopback);
      this.track(mock);
      mock.on("close", () => client.destroy());
      client.on("close", () => mock.destroy());
      mock.once("connect", () => {
        if (tunnel) {
          client.write("HTTP/1.1 200 Connection Established\r\n\r\n");
          if (first.length > end + 4) mock.write(first.subarray(end + 4));
        } else {
          const path = target.slice(`http://${authority}`.length);
          mock.write(
            Buffer.concat([
              Buffer.from(`${method} ${path} ${version}`),
              first.subarray(first.indexOf("\r\n")),
            ]),
          );
        }
        mock.pipe(client);
        client.pipe(mock);
        client.resume();
      });
    };
    client.on("data", read);
  });

  private track(socket: Socket) {
    this.sockets.add(socket);
    socket.on("error", () => socket.destroy());
    socket.once("close", () => this.sockets.delete(socket));
  }

  close() {
    this.server.close();
    for (const socket of this.sockets) socket.destroy();
  }
}

/** Keep only a short diagnostic tail for a child that exits during startup. */
async function diagnosticsTail(stream: ReadableStream<Uint8Array>) {
  const reader = stream.getReader();
  const decoder = new TextDecoder();
  let last = "";
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return (last + decoder.decode()).slice(-1200);
      last = (last + decoder.decode(value, { stream: true })).slice(-1200);
    }
  } finally {
    reader.releaseLock();
  }
}

export interface Credentials {
  origin: string;
  keys: [string, string];
}

function field(record: Obj, name: string): string {
  const value = record[name];
  if (!value || typeof value !== "string")
    throw new Error(`Missing dashboard field ${name}`);
  return value;
}

/** A developer's proxy must never receive local dashboard credentials. */
function localFetch(url: string, fields: RequestInit) {
  if (new URL(url).hostname !== loopback)
    throw new Error("Invalid dashboard URL");
  return fetch(url, { ...fields, proxy: false } as unknown as RequestInit);
}

function fnv1aResume(hash: number, input: string): number {
  let h = hash >>> 0;
  for (let i = 0; i < input.length; i++) {
    h ^= input.charCodeAt(i);
    h = (h + (h << 1) + (h << 4) + (h << 7) + (h << 8) + (h << 24)) >>> 0;
  }
  return h;
}

function prngFromHash(state: number, length: number): string {
  let s = state >>> 0;
  let result = "";
  while (result.length < length) {
    s = (s ^ (s << 13)) >>> 0;
    s = (s ^ (s >>> 17)) >>> 0;
    s = (s ^ (s << 5)) >>> 0;
    result += s.toString(16).padStart(8, "0");
  }
  return result.slice(0, length);
}

function solveBuiltinCap(
  token: string,
  count: number,
  size: number,
  difficulty: number,
): number[] {
  const tokenHash = fnv1aResume(2_166_136_261, token);
  const solutions: number[] = [];
  for (let i = 1; i <= count; i++) {
    const saltSeed = fnv1aResume(tokenHash, String(i));
    const targetSeed = fnv1aResume(saltSeed, "d");
    const salt = prngFromHash(saltSeed, size);
    const target = prngFromHash(targetSeed, difficulty);
    for (let nonce = 0; ; nonce++) {
      const digest = new Bun.CryptoHasher("sha256")
        .update(salt + nonce)
        .digest("hex");
      if (digest.startsWith(target)) {
        solutions.push(nonce);
        break;
      }
    }
  }
  return solutions;
}

/** The gateway has a channel type of its own for the decisions of OpenRouter. */
const providerType = ({ provider, dialect }: Target) =>
  provider === "openai_decisions" && dialect === "openrouter"
    ? "openrouter_decisions"
    : provider;

export class Gateway {
  private readonly proxy = new LoopbackProxy();
  private session = "";
  private base = "";
  private group = "";
  private provider?: string;
  private directory?: string;
  private process?: Subprocess;
  private keys?: Credentials["keys"];
  /** Pre-minted `force_named` keys. Route selection never mutates a shared key's mode. */
  private namedKeys?: Credentials["keys"];

  private async dashboard(
    path: string,
    body: Obj,
    method = "POST",
  ): Promise<Obj> {
    const response = await localFetch(`${this.base}/api/dashboard/${path}`, {
      method,
      headers: {
        "content-type": "application/json",
        ...(this.session ? { authorization: `Bearer ${this.session}` } : {}),
      },
      body: JSON.stringify(body),
      redirect: "error",
      signal: AbortSignal.timeout(15000),
    });
    if (!response.ok)
      throw new Error(
        `Dashboard ${method} ${path} failed with ${response.status}: ${(await response.text()).slice(0, 450)}`,
      );
    return object(await response.json());
  }

  async start(binary: string, timeout: number, envelopes = false) {
    await mkdir(artifacts, { recursive: true });
    this.directory = await mkdtemp(join(artifacts, "instance-"));
    const portReservation = createServer();
    const port = await listen(portReservation);
    const proxyPort = await listen(this.proxy.server);
    await new Promise<void>((resolveClose) =>
      portReservation.close(() => resolveClose()),
    );
    this.base = `http://${loopback}:${port}`;
    const diagnostics = join(this.directory, "gateway.log");
    this.process = Bun.spawn([resolve(binary), "serve"], {
      cwd: this.directory,
      stdin: "ignore",
      stdout: Bun.file(diagnostics),
      stderr: "pipe",
      env: {
        HOME: this.directory,
        TMPDIR: this.directory,
        MONOIZE_DATABASE_DSN: "sqlite://./data/test.db",
        MONOIZE_LISTEN: `${loopback}:${port}`,
        MONOIZE_UPSTREAM_PROXY_URL: `http://${loopback}:${proxyPort}`,
        HTTP_PROXY: `http://${loopback}:${proxyPort}`,
        HTTPS_PROXY: `http://${loopback}:${proxyPort}`,
        ALL_PROXY: `http://${loopback}:${proxyPort}`,
        NO_PROXY: loopback,
        MONOIZE_TRUSTED_PROXY_CIDRS: "",
        TOKIO_WORKER_THREADS: "2",
        RUST_LOG: "warn",
      },
    });
    // Drain the pipe during migration so a noisy startup cannot block the child.
    const stderr = diagnosticsTail(
      this.process.stderr as ReadableStream<Uint8Array>,
    ).catch(() => "Diagnostics unavailable.");
    const deadline = performance.now() + 60000;
    while (true) {
      if (this.process.exitCode !== null)
        throw new Error(
          `Gateway exited during startup: ${this.redact(await stderr)}`,
        );
      if (performance.now() > deadline)
        throw new Error("Dashboard not ready within 60 seconds");
      const response = await localFetch(
        this.base + "/api/dashboard/settings/public",
        {
          redirect: "error",
          signal: AbortSignal.timeout(1000),
        },
      ).catch(() => null);
      if (response) {
        await response.body?.cancel();
        if (response.ok) break;
      }
      await Bun.sleep(60);
    }
    const challenge = await this.dashboard("captcha/challenge", {});
    const challengeToken = field(challenge, "token");
    const params = object(challenge.challenge);
    const solutions = solveBuiltinCap(
      challengeToken,
      Number(params.c),
      Number(params.s),
      Number(params.d),
    );
    const redeemed = await this.dashboard("captcha/redeem", {
      token: challengeToken,
      solutions,
    });
    const captchaToken = field(redeemed, "token");
    const auth = await this.dashboard("auth/register", {
      username: "protocol_admin",
      password: crypto.randomUUID(),
      captcha_token: captchaToken,
    });
    this.session = field(auth, "token");
    const admin = object(auth.user);
    const userId = field(admin, "id");
    const group = await this.dashboard("groups", {
      name: "protocol",
      authorized_user_ids: [userId],
    });
    this.group = field(group, "id");
    await this.dashboard("users/" + userId, { balance_unlimited: true }, "PUT");
    await this.dashboard(
      "settings",
      {
        price_sync_auto_enabled: false,
        global_transforms: [],
        global_model_redirects: [],
        reasoning_suffix_map: {},
        monoize_request_capture_enabled: false,
        monoize_honor_rate_limit: false,
        // Conformance checks transparent forwarding, including account headers.
        monoize_mask_sensitive_info: false,
        monoize_request_timeout_ms: timeout * 3,
        monoize_stream_idle_timeout_ms: timeout * 3,
      },
      "PUT",
    );
    // Default keys omit responses_ws_mode to exercise the production default.
    const key = async (name: string, mode?: "force_named") =>
      field(
        await this.dashboard("tokens", {
          name,
          reasoning_envelope_enabled: envelopes,
          transforms: [],
          ...(mode ? { responses_ws_mode: mode } : {}),
        }),
        "key",
      );
    this.keys = [await key("client-a"), await key("client-b")];
    this.namedKeys = [
      await key("client-a-named", "force_named"),
      await key("client-b-named", "force_named"),
    ];
  }

  /** Change only the isolated instance's provider. The test defines all expected wire messages separately. */
  async route(target: Target, port: number): Promise<Credentials> {
    if (!this.keys || !this.namedKeys) throw new Error("Gateway not started");
    // Native multiplexed Standard Responses WebSocket targets assert verbatim upstream
    // stream_id values. Every other target keeps the production defaults.
    const named =
      target.responses?.multiplex === true &&
      target.responses.dialect !== "codex" &&
      target.responses.transport !== "http";
    const fixture = `http://${loopback}:${port}`;
    const destination = fixture + (target.base ?? "");
    if (
      new URL(destination).origin !== fixture ||
      (target.base && !target.base.startsWith("/"))
    )
      throw new Error("Target path must use the fixture origin");
    this.proxy.destination = port;
    const aliases = { [target.model]: target.model, ...target.models };
    const models = Object.fromEntries(
      Object.entries(aliases).map(([alias, model]) => [
        alias,
        { multiplier: "1", redirect: alias === model ? null : model },
      ]),
    );
    const config = {
      name: "protocol",
      enabled: true,
      max_retries: 0,
      channel_max_retries: 0,
      channel_retry_interval_ms: 0,
      circuit_breaker_enabled: false,
      honor_rate_limit_override: false,
      allow_free_when_unpriced_override: true,
      allow_free_when_missing_usage_override: true,
      group_ids: [this.group],
      transforms: [],
      // Off by default, because another model answers and is billed.
      forwarding: { fallback: true },
      channels: [
        {
          name: "loopback",
          provider_type: providerType(target),
          chat_dialect:
            target.provider === "chat_completion" ? target.dialect : undefined,
          extra_headers: target.headers,
          responses: named
            ? { ...target.responses, named_streams: "preserve" }
            : target.responses,
          websocket_supported: target.responses
            ? target.responses.transport !== "http"
            : undefined,
          base_url: destination,
          api_key: providerKey,
          weight: 1,
          enabled: true,
          models,
        },
      ],
    };
    const result = this.provider
      ? await this.dashboard("providers/" + this.provider, config, "PUT")
      : await this.dashboard("providers", config);
    this.provider = field(result, "id");
    return { origin: this.base, keys: named ? this.namedKeys : this.keys };
  }

  get blockedConnections() {
    return this.proxy.blocked;
  }

  redact(message: string) {
    const keys = [...(this.keys ?? []), ...(this.namedKeys ?? [])];
    for (const secret of [this.session, ...keys]) {
      if (secret) message = message.replaceAll(secret, "<local-key>");
    }
    return message;
  }

  async close() {
    if (this.process && this.process.exitCode === null) {
      this.process.kill("SIGTERM");
      const force = setTimeout(() => this.process?.kill("SIGKILL"), 3500);
      try {
        await this.process.exited;
      } finally {
        clearTimeout(force);
      }
    }
    this.proxy.close();
    if (this.directory)
      await rm(this.directory, { recursive: true, force: true });
  }
}
