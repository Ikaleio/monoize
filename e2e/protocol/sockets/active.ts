import {
  check,
  inspect,
  listenFor,
  offer,
  prefix,
  push,
  send,
  stream,
  ws,
  type Obj,
  type Request,
  type Step,
} from "../contract";
import { type Generation } from "../examples";
import { numbered } from "../fixtures/responses";
import { exchange, split } from "../output";
import {
  type Channel,
  events,
  frames,
  main,
  message,
  socketPair,
} from "./common";

export interface Submission {
  body: Obj;
  /** Acknowledgments delivered on the active lane while the parent remains open. */
  ack?: Obj;
  upstream?: Request;
}

export interface InteractiveOptions {
  /** Emit controls after this many events. The default is immediately after the first output witness. */
  after?: number;
  /** Codex permits event streams that omit the public sequence counter. */
  preserveNumbers?: boolean;
}

/** Controls and model output share one unread lane. Compare their complete order at the parent boundary. */
export function interactive(
  key: string,
  wire: Generation,
  ch: Channel,
  operations: Submission[],
  options: InteractiveOptions = {},
) {
  const turn = socketPair(wire, ch);
  const gate = turn.observation;
  if (!gate || !("first" in gate))
    throw new Error("An interactive parent requires real output");
  const [head] = split(turn.offered, gate);
  const n = head.feed!.frames.length;
  const pos = options.after ?? n;
  if (pos < 1 || pos > n)
    throw new Error(
      "Control exchange must start during the first output batch",
    );
  const acks = operations.flatMap((op) => (op.ack ? [op.ack] : []));
  const all = [
    ...wire.events.slice(0, pos),
    ...acks,
    ...wire.events.slice(pos),
  ];
  const planned = options.preserveNumbers ? all : numbered(all);
  const visible = (length: number) => frames(planned.slice(0, length), ch.lane);
  const steps: Step[] = [send(key, turn.client), inspect(key, turn.upstream)];
  const deliver = (low: number, high: number) => {
    const part = {
      ...events(planned.slice(low, high), ch.lane),
      headers: wire.replyHeaders,
    };
    steps.push(offer(key, part, "head"), {
      op: "observe",
      key,
      gate,
      source: key,
    });
  };
  if (pos < n) {
    const opening = key + "_opening";
    steps.push(
      push(opening, ch.socket ?? main, ch.lane),
      offer(opening, stream("ws", visible(pos))),
    );
  } else deliver(0, pos);
  steps.push(prefix(key, visible(pos)));
  let cursor = pos;
  for (const [index, operation] of operations.entries()) {
    const id = key + "_control_" + index;
    const client = message(operation.body, ch, ch.lane);
    const up = operation.upstream ?? client;
    steps.push(send(id, client), inspect(id, up));
    if (operation.ack) {
      steps.push(
        offer(id, events([planned[cursor++]], ch.lane)),
        prefix(key, visible(cursor)),
      );
    } else steps.push(offer(id, ws()));
    // The parent assertion consumes this lane, including acknowledgments interleaved with its output.
    steps.push(check(id, ws(), "no-output"));
  }
  if (pos < n) deliver(cursor, n + acks.length);
  const through = n + acks.length;
  const finish = [
    offer(key, events(planned.slice(through), ch.lane), "tail"),
    check(
      key,
      stream("ws", visible(planned.length), undefined, wire.replyHeaders),
    ),
  ];
  return { steps, finish, next: planned.length, prefix: visible(through) };
}

/** Check an event for which the API requires no new client message. */
export function notice(key: string, notices: Obj[], ch: Channel = {}): Step[] {
  const response = events(notices, ch.lane);
  return [
    listenFor(key, ch.socket ?? main, ch.lane),
    push(key, ch.socket ?? main, ch.lane),
    offer(key, response),
    check(key, response, "no-output"),
  ];
}

/** An automatic successor gets its own live gate and never sends a synthetic client create. */
export function successor(
  key: string,
  wire: Generation,
  ch: Channel = {},
): Step[] {
  return [
    listenFor(key, ch.socket ?? main, ch.lane),
    push(key, ch.socket ?? main, ch.lane),
    ...exchange(key, socketPair(wire, ch)).slice(2),
  ];
}
