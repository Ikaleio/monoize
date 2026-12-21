import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import {
  modes,
  type Mode,
  type Reply,
  type Specimen,
  type Step,
} from "./contract";
import {
  object,
  containsSignal,
  endsOutput,
  laneOf,
  outputs,
  remaining,
  split,
} from "./output";

type Action<K extends Step["op"]> = Extract<Step, { op: K }>;
type Obligation = {
  document: string;
  modes: Mode[];
  source: string;
  requirement: string;
};

/** Read the independent requirements. Never infer required IDs or transports from examples. */
export function inventory(): Map<string, Obligation> {
  const root = join(import.meta.dir, "spec");
  const rows = new Map<string, Obligation>();
  const entries = readdirSync(root);
  const seen = new Set<string>();
  const retired: string[] = [];
  for (const lock of entries.filter((f) => f.endsWith(".sha256"))) {
    const hashes = readFileSync(join(root, lock), "utf8");
    for (const line of hashes.trim().split("\n")) {
      const [hash, file] = line.split(/\s+/);
      if (!file || !entries.includes(file) || seen.has(file))
        throw new Error("Invalid inventory entry " + line);
      seen.add(file);
      const contents = readFileSync(join(root, file), "utf8");
      if (createHash("sha256").update(contents).digest("hex") !== hash)
        throw new Error("Inventory digest mismatch in " + file);
      if (file === "retired.json")
        retired.push(...Object.keys(JSON.parse(contents)));
      if (!file.endsWith(".md")) continue;
      for (const row of contents.split("\n")) {
        if (!/^\| [a-z0-9]+\./.test(row)) continue;
        const [, key, transport, source, ...text] = row
          .split("|")
          .map((s) => s.trim());
        const required = transport.split("+") as Mode[];
        if (
          rows.has(key) ||
          !source ||
          !text[0] ||
          !required.every((m) => modes.includes(m))
        )
          throw new Error("Invalid or duplicate inventory row " + key);
        rows.set(key, {
          document: file,
          modes: required,
          source,
          requirement: text.slice(0, -1).join("|"),
        });
      }
    }
  }
  for (const file of entries)
    if (/\.(md|json)$/.test(file) && !seen.has(file))
      throw new Error("Unpinned inventory file " + file);
  for (const id of retired)
    if (!rows.delete(id)) throw new Error("Unknown retired requirement " + id);
  if (!rows.size) throw new Error("Missing inventory");
  return rows;
}

function streamOutput(reply?: Reply) {
  return reply?.feed?.frames.filter((frame) => outputs(frame).length > 0) ?? [];
}

function deliveryCount(reply: Reply) {
  return (
    reply.feed?.frames.filter((frame) => {
      const row = object(frame.data);
      if (outputs(frame).length) return true;
      if (
        row.type === "image_generation.completed" ||
        row.type === "image_edit.completed"
      )
        return !!row.b64_json;
      return (
        row.type === "response.output_item.done" &&
        object(row.item).type === "image_generation_call" &&
        !!object(row.item).result
      );
    }).length ?? 0
  );
}

function checkLane(reply: Reply, id: string, fail: (reason: string) => never) {
  if (reply.feed?.mode !== "ws") return;
  for (const frame of reply.feed.frames) {
    const lane = laneOf(frame.data);
    if (lane !== id) fail("Expected event belongs to another lane");
  }
}

type Fail = (reason: string) => never;

class ValidationState {
  readonly sent = new Map<string, Action<"send">>();
  readonly upgrades = new Map<string, string>();
  readonly inspected = new Map<string, string>();
  readonly pending = new Map<string, Reply>();
  readonly first = new Map<string, Reply>();
  readonly observed = new Map<string, Action<"observe">>();
  readonly held = new Map<string, Action<"observe">>();
  readonly released = new Set<string>();
  readonly closedClients = new Set<string>();
  readonly discarded = new Map<string, Reply>();
  readonly verified = new Set<string>();
  readonly written = new Set<string>();
}

function validateOffer(
  step: Action<"offer">,
  state: ValidationState,
  fail: Fail,
) {
  const { key } = step;
  const { inspected, written, pending, first, held, released } = state;
  if (!inspected.has(key) || written.has(key))
    fail("Missing or reused inspection " + key);
  const feed = step.reply.feed;
  checkLane(step.reply, inspected.get(key)!, fail);
  if (step.portion === "head") {
    if (!feed || pending.has(key) || feed.disconnect)
      fail("Invalid stream head " + key);
    pending.set(key, step.reply);
    first.set(key, step.reply);
  } else {
    if (step.portion === "tail") {
      const witness = held.get(key);
      const head = pending.get(key)?.feed;
      if (!witness || !feed || !head || head.mode !== feed.mode)
        fail("Missing held output " + key);
      if (!remaining(feed.frames, witness.gate.later))
        fail("No matching withheld payload " + key);
      pending.delete(key);
      released.add(key);
    } else {
      if (pending.has(key)) fail("Expected tail for " + key);
      first.set(key, step.reply);
    }
    written.add(key);
  }
}

function validateDiscard(
  step: Action<"discard">,
  state: ValidationState,
  fail: Fail,
) {
  const { key } = step;
  const {
    sent,
    held,
    closedClients,
    pending,
    inspected,
    released,
    written,
    discarded,
  } = state;
  const client = sent.get(key)?.client;
  const witness = held.get(key);
  const feed = step.withheld.feed;
  if (
    !client?.socket ||
    !closedClients.has(client.socket) ||
    !pending.has(key) ||
    !witness ||
    witness.key !== key ||
    !feed ||
    feed.mode !== "ws" ||
    !remaining(feed.frames, witness.gate.later)
  )
    fail(
      "Cancellation requires a witnessed live WebSocket, a caller close and distinct withheld output",
    );
  checkLane(step.withheld, inspected.get(key)!, fail);
  pending.delete(key);
  released.add(key);
  written.add(key);
  discarded.set(key, step.withheld);
}

function validateObservation(
  step: Action<"observe">,
  state: ValidationState,
  fail: Fail,
) {
  const { key } = step;
  const { pending, sent, verified, held, observed } = state;
  const { gate, source } = step;
  const head = pending.get(source)?.feed;
  if (
    !sent.has(key) ||
    verified.has(key) ||
    held.has(source) ||
    observed.has(key) ||
    !head ||
    head.frames.some((f) => endsOutput(f, gate.first)) ||
    !containsSignal(head.frames, gate.first) ||
    containsSignal(head.frames, gate.later)
  )
    fail("Unproven hold for " + key);
  held.set(source, step);
  observed.set(key, step);
}

function validateCheck(
  step: Action<"check">,
  state: ValidationState,
  fail: Fail,
  spec: Specimen,
) {
  const { key } = step;
  const { sent, verified, observed, first, written, released, discarded } =
    state;
  const client = sent.get(key)?.client;
  if (!client || verified.has(key)) fail("Missing or duplicate client " + key);
  const { expected, control } = step;
  const witness = observed.get(key);
  const upstream = first.get(witness?.source ?? step.source ?? key);
  if (
    step.source &&
    (!upstream || !written.has(step.source) || step.control !== "collect")
  )
    fail("Invalid collected source for " + key);
  const feed = expected.feed;
  checkLane(expected, client.lane ?? laneOf(client.body), fail);
  if (witness) {
    if (control || !released.has(witness.source) || !feed)
      fail("Invalid downstream witness " + key);
    const unused = discarded.get(key)?.feed;
    const whole = unused
      ? {
          ...expected,
          feed: { ...feed, frames: [...feed.frames, ...unused.frames] },
        }
      : expected;
    split(whole, {
      first: witness.gate.visible ?? witness.gate.first,
      later: witness.gate.visibleLater ?? witness.gate.later,
    });
  } else if (feed || upstream?.feed) {
    if (!control) fail("Stream lacks a gate or named exception " + key);
    const clientOut = streamOutput(expected);
    const serverOut = streamOutput(upstream);
    if (control === "collect") {
      if (feed || !upstream?.feed)
        fail("Collection requires a nonstreaming client " + key);
    } else if (control === "terminal-only") {
      if (
        !written.has(key) ||
        !upstream?.feed ||
        !feed ||
        deliveryCount(upstream) > 1 ||
        deliveryCount(expected) > 1 ||
        !spec.note
      )
        fail("Expected a documented single-result transport " + key);
    } else if (serverOut.length || clientOut.length) {
      fail("Output-bearing stream needs a causal gate " + key);
    }
  }
  verified.add(key);
}

/** Also inspect manually interleaved dialogues. A complete transcript alone cannot prove early delivery. */
export function validate(spec: Specimen) {
  function fail(reason: string): never {
    throw new Error(spec.id + " · " + reason);
  }
  if (!spec.covers.length || !spec.steps.length)
    fail("Empty case or missing requirement");
  const state = new ValidationState();
  const {
    sent,
    upgrades,
    inspected,
    pending,
    closedClients,
    verified,
    written,
  } = state;
  let gates = 0;
  for (const step of spec.steps) {
    if (step.op === "close" && step.side === "client")
      closedClients.add(step.socket);
    if (!("key" in step)) continue;
    const { key } = step;
    switch (step.op) {
      case "send":
        if (sent.has(key)) fail("Duplicate send " + key);
        if (step.client.socket) {
          const { socket, auth, path, headers, clientKey } = step.client;
          const identity = JSON.stringify([
            clientKey ?? 0,
            auth ?? "bearer",
            path,
            Object.entries(headers ?? {}).sort(([a], [b]) =>
              a.localeCompare(b),
            ),
          ]);
          const prior = upgrades.get(socket);
          if (prior && prior !== identity)
            fail(
              "Change the socket name when changing handshake credentials or headers",
            );
          upgrades.set(socket, identity);
        }
        sent.set(key, step);
        break;
      case "listen":
        if (sent.has(key) || !upgrades.has(step.socket))
          fail("Undeclared receive socket " + key);
        sent.set(key, {
          op: "send",
          key,
          client: { path: "", socket: step.socket, lane: step.lane },
        });
        break;
      case "prefix":
        if (!sent.has(key) || verified.has(key) || !step.frames.length)
          fail("Invalid unread prefix " + key);
        break;
      case "push":
      case "inspect":
        if (inspected.has(key)) fail("Duplicate provider input " + key);
        if (
          step.op === "inspect" &&
          step.afterRelease &&
          !written.has(step.afterRelease)
        )
          fail("Missing a prior completion barrier " + step.afterRelease);
        inspected.set(
          key,
          step.op === "push"
            ? step.lane
            : (step.upstream.lane ?? laneOf(step.upstream.body)),
        );
        break;
      case "offer":
        validateOffer(step, state, fail);
        break;
      case "discard":
        validateDiscard(step, state, fail);
        break;
      case "observe":
        validateObservation(step, state, fail);
        gates++;
        break;
      case "check":
        validateCheck(step, state, fail, spec);
        break;
    }
  }
  if (
    !sent.size ||
    sent.size !== verified.size ||
    pending.size ||
    written.size !== inspected.size
  )
    fail("Incomplete dialogue");
  if (spec.covers.some((id) => id.startsWith("live.")) && !gates)
    fail("No positive streaming evidence for a live requirement");
  return gates;
}
