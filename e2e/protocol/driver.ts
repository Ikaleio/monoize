import type { Reply, Specimen, Step } from "./contract";
import type { Gateway } from "./gateway";
import { Activity, Clients, laneOf, type Peer, ReplyBuffer } from "./io";
import { Comparison, headerMap, localize, type Issue } from "./match";
import { normalizeReplyData, normalizeReplyFrames } from "./normalize";
import { Origin, type OriginHost } from "./origin";
import { Probe, endsOutput, isTerminal, remaining, object } from "./output";
import { objectArguments, regroup } from "./rechunk";
import { validate } from "./validate";
import { decode, mime, responseBytes } from "./wire";

interface Evidence {
  key: string;
  kind: string;
  source: string;
  /** Milliseconds on the same monotonic clock. The ordering is causal, not a latency target. */
  started: number;
  observed?: number;
  released?: number;
  cancelled?: boolean;
  responseId?: string;
  itemId?: string;
}

export interface Result {
  id: string;
  issues: Issue[];
  evidence: Evidence[];
  duration: number;
}

function span(expected: Reply, buffer: ReplyBuffer) {
  const feed = expected.feed;
  if (buffer.mode !== "ws") return buffer.samples.length;
  if (!feed) return 0;
  if (feed.disconnect) return buffer.samples.length;
  const last = feed.frames.at(-1);
  if (expected.rechunk && last && isTerminal(last)) {
    const final = object(last.data).type;
    const end =
      typeof final === "string"
        ? buffer.samples.findIndex((s) => object(s.frame.data).type === final)
        : buffer.samples.findIndex((s) => isTerminal(s.frame));
    return end < 0 ? Infinity : end + 1;
  }
  return feed.frames.filter((f) => f.comment === undefined).length;
}

function substituteMintedRequest(
  spec: Extract<Step, { op: "send" }>["client"],
  mintedIds: Map<string, string>,
) {
  if (!mintedIds.size) return spec;
  let body = spec.body;
  if (body && typeof body === "object" && !Array.isArray(body)) {
    const obj = body as Record<string, unknown>;
    if (
      typeof obj.previous_response_id === "string" &&
      mintedIds.has(obj.previous_response_id)
    ) {
      body = {
        ...obj,
        previous_response_id: mintedIds.get(obj.previous_response_id),
      };
    }
  }
  let path = spec.path;
  for (const [literal, minted] of mintedIds) {
    if (path.includes(literal)) path = path.replaceAll(literal, minted);
  }
  return body === spec.body && path === spec.path
    ? spec
    : { ...spec, path, body };
}

function sameReply(
  compare: Comparison,
  key: string,
  expected: Reply,
  actual: ReplyBuffer,
  mintedIds?: Map<string, string>,
) {
  const path = key + ".downstream";
  compare.compare(
    "reply",
    path + ".status",
    expected.status ?? (expected.feed?.mode === "ws" ? 101 : 200),
    actual.status,
  );
  compare.headers(
    "reply",
    path + ".headers",
    expected.headers,
    actual.headers,
    expected.absentHeaders,
  );
  const type = mime(actual.headers);
  const expectedType =
    headerMap(expected.headers)["content-type"]?.split(";")[0] ??
    (expected.feed?.mode === "sse" ? "text/event-stream" : "application/json");
  if (!actual.mode || actual.mode !== "ws") {
    if (
      expected.body !== undefined ||
      expected.feed ||
      expected.headers?.["content-type"]
    )
      compare.compare("reply", path + ".content-type", expectedType, type);
  }
  if (actual.malformed) compare.issue("stream", path, actual.malformed);
  else if (actual.problem && !expected.feed?.disconnect)
    compare.issue("stream", path, actual.problem);
  else if (actual.interrupted && !expected.feed?.disconnect)
    compare.issue("stream", path, "Unexpected transport interruption");
  compare.compare(
    "stream",
    path + ".transport",
    expected.feed?.mode ?? "json",
    actual.mode ?? "json",
  );
  if (expected.feed) {
    const wanted = expected.feed.frames;
    const preserveComments = wanted.some((f) => f.comment !== undefined);
    const count = span(expected, actual);
    const samples = actual.samples.splice(0, count);
    if (
      expected.maxMessageBytes &&
      samples.some((s) => (s.bytes ?? Infinity) > expected.maxMessageBytes!)
    )
      compare.issue(
        "reply",
        path + ".bytes",
        "WebSocket message exceeds the client limit",
      );
    const frames = samples
      .map((s) => s.frame)
      .filter((f) => preserveComments || f.comment === undefined);
    if (expected.rechunk) {
      try {
        const expectedUnits = regroup(wanted);
        const targetUnits = expected.argumentObjects
          ? objectArguments(expectedUnits)
          : expectedUnits;
        const actualUnits = regroup(frames);
        const normState = { mintedIds };
        compare.compare(
          "stream",
          path + ".events",
          targetUnits,
          actualUnits.map((unit, i) => {
            const exp = targetUnits[i];
            if (!exp) return unit;
            return {
              ...unit,
              data: normalizeReplyData(exp.data, unit.data, normState),
            };
          }),
        );
      } catch (error) {
        compare.issue("stream", path + ".events", String(error));
      }
    } else
      compare.compare(
        "stream",
        path + ".events",
        wanted,
        normalizeReplyFrames(wanted, frames, mintedIds),
      );
    if (expected.feed.disconnect && !actual.interrupted)
      compare.issue("stream", path, "Expected an interrupted response");
    return;
  }
  sameBody(compare, path, expected, actual, mintedIds);
}

function sameBody(
  compare: Comparison,
  path: string,
  expected: Reply,
  actual: ReplyBuffer,
  mintedIds?: Map<string, string>,
) {
  const raw = decode(
    Buffer.concat(actual.chunks),
    actual.headers["content-encoding"],
  );
  if (expected.body === undefined) {
    compare.compare(
      "reply",
      path + ".bytes",
      responseBytes(expected).toString("base64"),
      raw.toString("base64"),
    );
    return;
  }
  try {
    const parsed = JSON.parse(
      new TextDecoder("utf8", { fatal: true }).decode(raw),
    );
    compare.compare(
      "reply",
      path + ".body",
      expected.body,
      normalizeReplyData(expected.body, parsed, { mintedIds }),
    );
  } catch (error) {
    compare.issue("reply", path + ".body", String(error));
  }
}

class Dialogue {
  private readonly tracks = new Map<string, Evidence>();
  private readonly held = new Map<string, Extract<Step, { op: "observe" }>>();
  private readonly deliberateClose = new Set<string>();
  private readonly checked = new Set<string>();
  private readonly received = new Set<string>();
  private readonly shortCircuited = new Set<string>();
  private readonly mintedIds = new Map<string, string>();
  private readonly opened = performance.now();
  private readonly arrayKeys: Set<string>;

  constructor(
    private readonly plan: Specimen,
    private readonly origin: Origin,
    private readonly clients: Clients,
    private readonly comparison: Comparison,
    private readonly timeout: number,
  ) {
    this.arrayKeys = new Set(
      plan.steps.flatMap((s) =>
        s.op === "check" && s.expected.feed?.mode === "array" ? [s.key] : [],
      ),
    );
  }

  private client(key: string): ReplyBuffer {
    const found = this.clients.buffers.get(key);
    if (!found) throw new Error(`Unknown downstream request ${key}`);
    return found;
  }

  private peer(side: "client" | "provider", name: string): Peer {
    const peer = (
      side === "client" ? this.clients.peers : this.origin.peers
    ).get(name);
    if (!peer) throw new Error(`Unknown ${side} socket ${name}`);
    return peer;
  }

  private async witness(step: Extract<Step, { op: "observe" }>) {
    const { key, gate, source } = step;
    const record = this.tracks.get(source);
    if (!record || record.released !== undefined || record.kind)
      throw new Error(`Invalid live-output order for ${key}`);
    const buffer = this.client(key);
    const wanted = gate.visible ?? gate.first;
    this.held.set(source, step);
    record.kind = wanted.kind;
    record.key = key;
    // A heartbeat, an earlier request or another lane can wake us, but can never satisfy the predicate.
    let count = 0;
    let detected = false;
    let ended = false;
    const probe = new Probe(wanted);
    let active = true;
    let observedResponseId: string | undefined;
    const enough = () => {
      while (count < buffer.samples.length) {
        const sample = buffer.samples[count++];
        const event = object(sample.frame.data);
        if (sample.at < this.opened + record.started) continue;
        if (event.type === "response.created") {
          const id = object(event.response).id;
          if (typeof id === "string") {
            if (observedResponseId === undefined) observedResponseId = id;
            active = id === observedResponseId;
          }
        }
        if (!active) continue;
        if (
          observedResponseId &&
          typeof event.response_id === "string" &&
          event.response_id !== observedResponseId
        )
          continue;
        if (!detected && !ended) detected = probe.read(sample.frame);
        if (endsOutput(sample.frame, wanted)) ended = true;
      }
      return detected || buffer.ended || !!buffer.problem || ended;
    };
    await this.origin.activity.until(enough, this.timeout);
    // The same read callback may already have dispatched more events after the first match.
    enough();
    if (!detected || buffer.ended || ended || buffer.problem) {
      this.comparison.issue(
        "timing",
        key,
        `No valid ${wanted.kind} increment before release (${count} parsed events)`,
      );
    } else {
      record.observed = performance.now() - this.opened;
    }
  }

  private checkWithheld(record: Evidence) {
    const step = this.held.get(record.source);
    if (!step) throw new Error("Missing active output witness");
    this.held.delete(record.source);
    const lane = this.client(record.key);
    const frames = lane.samples
      .filter((sample) => sample.at >= this.opened + record.started)
      .map((s) => s.frame);
    if (remaining(frames, step.gate.visibleLater ?? step.gate.later))
      this.comparison.issue(
        "timing",
        record.key,
        "The withheld payload was visible before the provider released it",
      );
    if (
      frames.some((frame) =>
        endsOutput(frame, step.gate.visible ?? step.gate.first),
      ) ||
      (!record.cancelled && (lane.ended || lane.problem))
    )
      this.comparison.issue(
        "timing",
        record.key,
        "The downstream lane terminated before provider release",
      );
  }

  private async checkPrefix(step: Extract<Step, { op: "prefix" }>) {
    const buffer = this.client(step.key);
    if (
      !(await this.origin.activity.until(
        () => buffer.samples.length >= step.frames.length || buffer.ended,
        this.timeout,
      ))
    )
      this.comparison.issue(
        "sequence",
        step.key,
        "Missing ordered stream prefix",
      );
    if (
      step.pauseMs &&
      (await this.origin.activity.until(
        () => buffer.samples.length > step.frames.length || buffer.ended,
        step.pauseMs,
      ))
    )
      this.comparison.issue(
        "sequence",
        step.key,
        "The waiting lane progressed before the active request was released",
      );
    const unread = buffer.samples
      .slice(0, step.frames.length)
      .map((s) => s.frame);
    this.comparison.compare(
      "sequence",
      step.key + ".prefix",
      step.frames,
      unread,
    );
  }

  private async inspect(step: Extract<Step, { op: "inspect" }>) {
    const downstream = this.clients.buffers.get(step.key);
    const ready = await this.origin.activity.until(
      () =>
        this.origin.has(
          step.upstream.socket,
          step.upstream.socket
            ? (step.upstream.lane ?? laneOf(step.upstream.body))
            : undefined,
        ) || downstream?.ended === true,
      this.timeout,
    );
    if (!this.origin.incoming.length) {
      const expected = this.plan.steps.find(
        (s) => s.op === "check" && s.key === step.key,
      );
      const expectedStatus =
        expected?.op === "check" ? (expected.expected.status ?? 200) : 200;
      const expectedObj =
        expected?.op === "check" ? object(expected.expected.body) : {};
      const expectsClientError =
        (expectedStatus === 400 || expectedStatus === 422) &&
        ("error" in expectedObj ||
          "detail" in expectedObj ||
          (expected?.op === "check" && expected.control === "rejected"));
      if (
        downstream?.ended &&
        expectsClientError &&
        downstream.status === expectedStatus
      ) {
        this.shortCircuited.add(step.key);
        this.received.add(step.key);
        return;
      }
      const reason = ready
        ? `downstream ended with HTTP ${downstream?.status}`
        : "deadline exceeded";
      this.comparison.issue(
        "request",
        step.key,
        `Provider never received the expected request (${reason})`,
      );
      if (downstream?.ended) {
        if (expected?.op === "check")
          sameReply(this.comparison, step.key, expected.expected, downstream);
      }
      throw new Error("Cannot deliver the independent provider response");
    }
    this.origin.inspect(step.key, step.upstream, step.afterRelease);
  }

  private async offer(step: Extract<Step, { op: "offer" }>) {
    if (this.shortCircuited.has(step.key)) return;
    if (step.portion === "head") {
      if (this.tracks.has(step.key))
        throw new Error(`Duplicate gate for ${step.key}`);
      this.tracks.set(step.key, {
        key: step.key,
        source: step.key,
        kind: "",
        started: performance.now() - this.opened,
      });
    } else if (step.portion === "tail") {
      const record = this.tracks.get(step.key);
      if (!record || !record.kind || record.released !== undefined)
        throw new Error(`Missing gate for ${step.key}`);
      this.checkWithheld(record);
      record.released = performance.now() - this.opened;
    }
    await this.origin.publish(step.key, step.reply, step.portion);
    if (step.portion !== "head") this.received.add(step.key);
  }

  private async check(step: Extract<Step, { op: "check" }>) {
    const buffer = this.client(step.key);
    if (step.expected.feed?.disconnect) {
      const sent = this.plan.steps.find(
        (s) => (s.op === "send" || s.op === "listen") && s.key === step.key,
      );
      if (sent?.op === "send" && sent.client.socket)
        this.deliberateClose.add(sent.client.socket);
      if (sent?.op === "listen") this.deliberateClose.add(sent.socket);
    }
    const complete = () =>
      buffer.ended ||
      (!!buffer.problem && buffer.mode !== "ws") ||
      (buffer.mode === "ws" &&
        !step.expected.feed?.disconnect &&
        buffer.samples.length >= span(step.expected, buffer));
    if (!(await this.origin.activity.until(complete, this.timeout)))
      this.comparison.issue(
        "sequence",
        step.key,
        "Did not receive the complete downstream response",
      );
    if (this.shortCircuited.has(step.key)) {
      this.comparison.compare(
        "reply",
        step.key + ".downstream.status",
        step.expected.status ?? 400,
        buffer.status,
      );
      this.comparison.headers(
        "reply",
        step.key + ".downstream.headers",
        step.expected.headers,
        buffer.headers,
        step.expected.absentHeaders,
      );
      const raw = decode(
        Buffer.concat(buffer.chunks),
        buffer.headers["content-encoding"],
      );
      try {
        const parsed = JSON.parse(
          new TextDecoder("utf8", { fatal: true }).decode(raw),
        );
        const obj = object(parsed);
        const hasError =
          (typeof obj.detail === "string" && obj.detail.length > 0) ||
          (!!obj.error &&
            typeof obj.error === "object" &&
            Object.keys(object(obj.error)).length > 0);
        if (!hasError)
          this.comparison.issue(
            "reply",
            step.key + ".downstream.body",
            "Expected non-empty JSON error object",
          );
      } catch (error) {
        this.comparison.issue(
          "reply",
          step.key + ".downstream.body",
          String(error),
        );
      }
    } else
      sameReply(
        this.comparison,
        step.key,
        step.expected,
        buffer,
        this.mintedIds,
      );
    this.checked.add(step.key);
  }

  private async checkQuiet(step: Extract<Step, { op: "quiet" }>) {
    const hasPending = () =>
      step.side === "provider"
        ? this.origin.started(step.socket, step.lane)
        : [...this.clients.peers].some(
            ([name, peer]) =>
              (!step.socket || name === step.socket) &&
              [...peer.lanes].some(
                ([id, queue]) =>
                  (step.lane === undefined || step.lane === id) &&
                  queue.samples.length > 0,
              ),
          );
    if (await this.origin.activity.until(hasPending, step.ms))
      this.comparison.issue(
        "sequence",
        `${step.side}.quiet`,
        "Unexpected activity during an ordered pause",
      );
  }

  async act(step: Step) {
    const activity = this.origin.activity;
    switch (step.op) {
      case "send":
        await this.clients.send(
          step.key,
          substituteMintedRequest(step.client, this.mintedIds),
          this.arrayKeys.has(step.key),
        );
        break;
      case "listen":
        this.clients.buffers.set(
          step.key,
          this.peer("client", step.socket).lane(step.lane),
        );
        break;
      case "push":
        this.origin.bind(step.key, step.socket);
        break;
      case "prefix":
        await this.checkPrefix(step);
        break;
      case "inspect":
        await this.inspect(step);
        break;
      case "reject-upgrade":
        this.origin.reject(step);
        break;
      case "offer":
        await this.offer(step);
        break;
      case "observe":
        await this.witness(step);
        break;
      case "discard": {
        const record = this.tracks.get(step.key);
        if (!record || record.released !== undefined)
          throw new Error("No active provider hold to cancel");
        record.released = performance.now() - this.opened;
        record.cancelled = true;
        this.checkWithheld(record);
        this.received.add(step.key);
        break;
      }
      case "check":
        await this.check(step);
        break;
      case "quiet":
        await this.checkQuiet(step);
        break;
      case "ping": {
        if (!(await this.peer(step.side, step.socket).ping(this.timeout)))
          this.comparison.issue("sequence", step.socket, "Missing pong");
        break;
      }
      case "close": {
        const peer = this.peer(step.side, step.socket);
        if (peer.socket.readyState !== 1)
          this.comparison.issue(
            "sequence",
            step.socket,
            "Peer closed before the scripted close",
          );
        if (step.side === "client") this.deliberateClose.add(step.socket);
        const { socket } = this.peer(step.side, step.socket);
        if (step.code === 1006) socket.terminate();
        else socket.close(step.code, step.reason);
        break;
      }
      case "closed": {
        if (step.side === "client") this.deliberateClose.add(step.socket);
        const peer = this.peer(step.side, step.socket);
        await activity.until(() => peer.code !== undefined, this.timeout);
        if (peer.code === undefined)
          this.comparison.issue("sequence", step.socket, "Peer did not close");
        else if (step.code !== undefined)
          this.comparison.compare(
            "sequence",
            step.socket + ".close",
            step.code,
            peer.code,
          );
        if (step.reason !== undefined)
          this.comparison.compare(
            "sequence",
            step.socket + ".reason",
            step.reason,
            peer.reason,
          );
        break;
      }
    }
  }

  async finish() {
    const peers = [
      ...this.clients.peers.values(),
      ...this.origin.peers.values(),
    ];
    await Promise.all(
      peers.map(async (peer) => {
        if (
          peer.socket.readyState === 1 &&
          !(await peer.ping(this.timeout, true))
        )
          this.comparison.issue(
            "sequence",
            "drain",
            "No socket drain acknowledgment",
          );
      }),
    );
    this.origin.verify();
    for (const [name, peer] of this.clients.peers) {
      if (peer.malformed) this.comparison.issue("stream", name, peer.malformed);
      else if (peer.problem && !this.deliberateClose.has(name))
        this.comparison.issue("stream", name, peer.problem);
      if (peer.code && !this.deliberateClose.has(name))
        this.comparison.issue(
          "sequence",
          name,
          "Unexpected WebSocket close " + peer.code,
        );
      for (const [id, lane] of peer.lanes) {
        if (lane.samples.length > 0)
          this.comparison.issue(
            "sequence",
            name + "/" + id,
            `${lane.samples.length} unconsumed WebSocket messages`,
          );
      }
    }
    for (const key of this.clients.buffers.keys()) {
      if (!this.checked.has(key))
        this.comparison.issue("sequence", key, "No downstream assertion");
    }
    for (const key of this.origin.assigned.keys()) {
      if (!this.received.has(key))
        this.comparison.issue(
          "sequence",
          key,
          "Provider did not finish its scripted reply",
        );
    }
    for (const [key, item] of this.tracks) {
      if (
        item.released === undefined ||
        item.observed === undefined ||
        item.observed > item.released
      )
        this.comparison.issue("timing", key, "No causal proof for this stream");
    }
  }

  evidence() {
    return [...this.tracks.values()];
  }
}

async function deadline<T>(
  task: Promise<T>,
  ms: number,
  label: string,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      task,
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error(`Timeout at ${label}`)), ms);
      }),
    ]);
  } finally {
    if (timer) clearTimeout(timer);
  }
}

export async function execute(
  gateway: Gateway,
  specimen: Specimen,
  timeout: number,
  stopped = () => false,
  originHost?: OriginHost,
): Promise<Result> {
  const comparison = new Comparison();
  const activity = new Activity();
  const origin = new Origin(activity, comparison, specimen, originHost);
  const start = performance.now();
  let clients: Clients | undefined;
  let dialogue: Dialogue | undefined;
  let phase = "routing";
  try {
    phase = "validate";
    const port = await origin.start();
    const plan = localize(specimen, `http://127.0.0.1:${port}`);
    validate(plan);
    phase = "routing";
    clients = new Clients(
      await gateway.route(plan.target, port),
      activity,
      timeout,
    );
    const blockedAtStart = gateway.blockedConnections;
    dialogue = new Dialogue(plan, origin, clients, comparison, timeout);
    for (const step of plan.steps) {
      if (stopped()) throw new Error("Run interrupted before the next step");
      phase = step.op + ("key" in step ? "." + step.key : "");
      await deadline(dialogue.act(step), timeout + 1000, phase);
    }
    phase = "drain";
    await deadline(dialogue.finish(), timeout + 1000, phase);
    if (gateway.blockedConnections !== blockedAtStart)
      comparison.issue(
        "harness",
        "proxy",
        "A connection outside the fixture was blocked during the case",
      );
  } catch (error) {
    comparison.issue(
      phase === "routing" || phase === "validate" ? "harness" : "sequence",
      phase,
      String(error),
    );
  } finally {
    clients?.stop();
    origin.close();
  }
  return {
    id: specimen.id,
    duration: performance.now() - start,
    issues: comparison.issues.map((issue) => ({
      ...issue,
      message: gateway.redact(issue.message),
    })),
    evidence: dialogue?.evidence() ?? [],
  };
}
