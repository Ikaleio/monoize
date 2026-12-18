import {
  check,
  data,
  inspect,
  observe,
  offer,
  prefix,
  push,
  request,
  send,
  specimen,
  stream,
  type Frame,
  type Gate,
  type Headers,
  type Obj,
  type Pair,
  type Reply,
  type Request,
  type Specimen,
  type Step,
  type Target,
} from "../contract";
import {
  type Generation,
  type Interface,
  nativeGeneration,
  responsesTarget,
  same,
} from "../examples";
import { astra, respond } from "../fixtures/responses";
import { exchange, split } from "../output";
import { input, timed, user } from "../responses/common";

export const standard = (model = astra) =>
  responsesTarget(model, "ws", { continuation: true, auto_prefix: false });
export const multiplex = (fork = false, model = astra) =>
  responsesTarget(model, "ws", {
    continuation: true,
    auto_prefix: false,
    multiplex: true,
    fork,
  });

export interface Channel {
  socket?: string;
  lane?: string;
  headers?: Headers;
  path?: string;
  clientKey?: 0 | 1;
}

export const main = "session";
export const path = "/v1/responses";
export const api = (ch: Channel = {}): Interface => ({
  family: "responses",
  ...ch,
  socket: ch.socket ?? main,
  path: ch.path ?? path,
});

export function scoped(value: Obj, lane?: string): Obj {
  return lane === undefined || lane === ""
    ? value
    : { ...value, stream_id: lane };
}

export function frames(events: Obj[], lane?: string): Frame[] {
  return events.map((event) => data(scoped(event, lane)));
}

export function events(values: Obj[], lane?: string): Reply {
  return stream("ws", frames(values, lane));
}

/** Some controls identify their lane indirectly by response ID. */
export function message(
  value: Obj,
  ch: Channel = {},
  replyLane?: string,
): Request {
  return request(ch.path ?? path, value, {
    socket: ch.socket ?? main,
    headers: ch.headers ?? {},
    clientKey: ch.clientKey,
    ...(replyLane === undefined ? {} : { lane: replyLane }),
  });
}

export function create(body: Obj, ch: Channel = {}, replyLane?: string) {
  return message(
    scoped({ type: "response.create", ...body }, ch.lane),
    ch,
    replyLane,
  );
}

export function socketPair(wire: Generation, ch: Channel = {}): Pair {
  const pair = nativeGeneration("ws", api(ch), wire);
  if (ch.clientKey !== undefined) pair.client.clientKey = ch.clientKey;
  return pair;
}

export function turn(name: string, extra: Obj = {}, index = 0, model = astra) {
  const body: Obj = input(
    [user("Depart from " + name + ".")],
    { store: false, ...extra },
    model,
  );
  return timed(
    respond(
      body,
      ["⟦" + name + "⟧", " → " + name + "港"],
      {
        id: "resp_" + name,
        common: {
          previous_response_id: body.previous_response_id ?? null,
          ...(body.service_tier ? { service_tier: body.service_tier } : {}),
        },
      },
      "msg_" + name,
    ),
    index,
  );
}

export const make = (
  name: string,
  ch: Channel = {},
  extra: Obj = {},
  index = 0,
  model = astra,
) => socketPair(turn(name, extra, index, model), ch);

export function continuation(
  name: string,
  prior: string,
  ch: Channel = {},
  index = 1,
  extra: Obj = {},
) {
  return make(
    name,
    ch,
    { previous_response_id: "resp_" + prior, ...extra },
    index,
  );
}

export const problem = (
  code: string | null,
  param: string | null,
  message: string,
  status = 400,
  extra: Obj = {},
): Obj => ({
  type: "error",
  status,
  error: {
    type: status >= 500 ? "server_error" : "invalid_request_error",
    code,
    param,
    message,
    ...extra,
  },
});

export function failure(
  body: Obj,
  error: Obj,
  ch: Channel = {},
  lane = ch.lane,
  unscoped = false,
): Pair {
  const output = unscoped ? "" : lane;
  return same(create(body, ch, output), events([error], output), {
    control: "rejected",
  });
}

export function miss(
  id: string,
  ch: Channel = {},
  extra: Obj = {},
  model = astra,
): Pair {
  const responseId = "resp_" + id;
  return failure(
    input(
      [user("Use this parent.")],
      { store: false, previous_response_id: responseId, ...extra },
      model,
    ),
    problem(
      "previous_response_not_found",
      "previous_response_id",
      "Previous response with id '" + responseId + "' not found.",
    ),
    ch,
  );
}

export function socketCase(
  id: string,
  covers: string,
  target: Target,
  steps: Step[],
  note?: string,
): Specimen {
  return specimen("ws/" + id, covers, "ws", target, steps, note);
}

export function chain(
  id: string,
  covers: string,
  target: Target,
  pairs: Pair[],
  note?: string,
) {
  return socketCase(
    id,
    covers,
    target,
    pairs.flatMap((pair, i) => exchange("t" + i, pair)),
    note,
  );
}

/** Delay upstream progress independently for each client operation. */
export function held(key: string, pair: Pair, afterRelease?: string) {
  const { client, upstream, offered, expected, observation } = pair;
  if (!observation || !("first" in observation))
    throw new Error("Expected two output fragments for " + key);
  const gate: Gate = observation;
  const [head, tail] = split(offered, gate);
  const [visible] = split(expected, {
    first: gate.visible ?? gate.first,
    later: gate.visibleLater ?? gate.later,
  });
  const submit = send(key, client);
  const capture = inspect(key, upstream, afterRelease);
  const publish = offer(key, head, "head");
  const witness = observe(key, gate);
  const finish = [offer(key, tail, "tail"), check(key, expected)];
  const start = [submit, capture, publish, witness];
  return {
    key,
    submit,
    capture,
    publish,
    witness,
    start,
    finish,
    visible: visible.feed!.frames,
    head,
    tail,
    gate,
  };
}

/** Stop a native socket after in_progress, before any item data or model delta. */
export function beginAtProgress(
  phase: ReturnType<typeof held>,
  ch: Channel = {},
) {
  const lead = phase.key + "-opening";
  const source = phase.head.feed!;
  if (
    source.mode !== "ws" ||
    (source.frames[1]?.data as Obj)?.type !== "response.in_progress"
  )
    throw new Error("Expected a WebSocket creation and progress event");
  const begin = [
    phase.submit,
    phase.capture,
    push(lead, ch.socket ?? main, ch.lane),
    offer(lead, stream("ws", source.frames.slice(0, 2))),
    prefix(phase.key, phase.visible.slice(0, 2), 60),
  ];
  const resume = [
    offer(
      phase.key,
      { ...phase.head, feed: { ...source, frames: source.frames.slice(2) } },
      "head",
    ),
    phase.witness,
  ];
  return { begin, resume };
}
