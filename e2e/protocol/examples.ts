import {
  type Auth,
  type Frame,
  type Headers,
  type Mode,
  type Obj,
  type Observation,
  type Pair,
  type Provider,
  type Reply,
  type Request,
  type Specimen,
  type Step,
  type Target,
  data,
  named,
  request,
  specimen,
  stream,
} from "./contract";
import { exchange } from "./output";

export type Plan = Iterable<Specimen>;
export type Destination = Target | ((mode: Mode) => Target);

export function route(
  provider: Provider,
  model: string,
  extra: Partial<Target> = {},
): Target {
  return { provider, model, ...extra };
}

export function responsesTarget(
  model: string,
  mode: Mode,
  options: Partial<NonNullable<Target["responses"]>> = {},
): Target {
  return route("responses", model, {
    responses: {
      dialect: "standard",
      transport: mode === "ws" ? "follow" : "http",
      ...options,
    },
  });
}

/** Native protocols have an identity oracle. It takes only authored client and server fixtures. */
export function same(
  client: Request,
  offered: Reply,
  observation?: Observation,
  upstream = client,
): Pair {
  return { client, upstream, offered, expected: offered, observation };
}

export function dialogue(
  id: string,
  covers: string,
  mode: Mode,
  target: Target,
  exchanges: Pair[],
  note?: string,
): Specimen {
  const steps = exchanges.flatMap((pair, n) => exchange(`t${n + 1}`, pair));
  return specimen(id, covers, mode, target, steps, note);
}

export function* variants<M extends Mode>(
  id: string,
  covers: string,
  modes: readonly M[],
  target: Destination,
  plan: (mode: M) => Pair | Pair[],
  note?: string,
): Generator<Specimen> {
  for (const mode of modes) {
    const example = plan(mode);
    yield dialogue(
      `${id}/${mode}`,
      covers,
      mode,
      typeof target === "function" ? target(mode) : target,
      Array.isArray(example) ? example : [example],
      note,
    );
  }
}

export function single(
  id: string,
  covers: string,
  target: Target,
  pair: Pair,
  note?: string,
) {
  return dialogue(id, covers, "json", target, [pair], note);
}

export interface Generation {
  body: Obj;
  /** A separately authored complete server object. */
  result: Obj;
  events: Obj[];
  gate: Observation;
  headers?: Headers;
  replyHeaders?: Headers;
  /** Defaults to a missing field for JSON and true for SSE. */
  streamOptions?: Obj;
  fragment?: boolean;
  disconnect?: boolean;
  omitDone?: boolean;
}

export type Family = "chat" | "messages" | "responses" | "gemini";

export interface Interface {
  family: Family;
  path?: string;
  upstreamPath?: string;
  upstreamAuth?: Auth;
  auth?: Auth;
  headers?: Headers;
  version?: "v1" | "v1beta";
  socket?: string;
  lane?: string;
  base?: string;
  encoding?: Request["encoding"];
  dataOnly?: boolean;
}

export function generationRequest(
  mode: Mode,
  api: Interface,
  item: Pick<Generation, "body" | "headers" | "streamOptions">,
): Request {
  const { family, auth, encoding } = api;
  const headers = { ...api.headers, ...item.headers };
  const body = { ...item.body };
  if (family === "gemini") {
    const model = String(body.model);
    delete body.model;
    const method =
      mode === "json" ? "generateContent" : "streamGenerateContent";
    const path =
      api.path ??
      `/${api.version ?? "v1beta"}/models/${model}:${method}${mode === "sse" ? "?alt=sse" : ""}`;
    return request(path, body, {
      headers,
      auth: auth ?? "x-goog-api-key",
      encoding,
    });
  }
  const path =
    api.path ?? (family === "chat" ? "/v1/chat/completions" : "/v1/" + family);
  if (mode === "ws") {
    if (item.streamOptions !== undefined)
      body.stream_options = item.streamOptions;
    const frame = {
      type: "response.create",
      ...(api.lane ? { stream_id: api.lane } : {}),
      ...body,
    };
    return request(path, frame, {
      headers,
      auth,
      socket: api.socket ?? "main",
    });
  }
  if (mode === "sse") {
    body.stream = true;
    if (item.streamOptions !== undefined)
      body.stream_options = item.streamOptions;
  }
  return request(path, body, { headers, auth, encoding });
}

export function generationFrames(
  mode: Exclude<Mode, "json">,
  api: Interface,
  events: Obj[],
): Frame[] {
  if (mode === "ws")
    return events.map((event) =>
      data(api.lane ? { ...event, stream_id: api.lane } : event),
    );
  const frames = events.map((event) =>
    api.family === "chat" || api.family === "gemini" || api.dataOnly
      ? data(event)
      : named(event),
  );
  if (api.family === "chat") frames.push(data("[DONE]"));
  return frames;
}

export function generationReply(
  mode: Mode,
  api: Interface,
  item: Generation,
): Reply {
  if (mode === "json") return { body: item.result, headers: item.replyHeaders };
  const frames = generationFrames(mode, api, item.events);
  if ((item.disconnect || item.omitDone) && api.family === "chat") frames.pop();
  return stream(
    mode,
    frames,
    { fragment: item.fragment, disconnect: item.disconnect },
    item.replyHeaders,
  );
}

export function providerRequest(down: Request, api: Interface): Request {
  const headers = { ...down.headers };
  const absentHeaders = [...(down.absentHeaders ?? [])];
  for (const name of ["anthropic-workspace-id", "anthropic-user-profile-id"]) {
    if (name in headers) {
      delete headers[name];
      absentHeaders.push(name);
    }
  }
  return {
    ...down,
    headers,
    absentHeaders,
    path: api.upstreamPath ?? (api.base ?? "") + down.path,
    auth: api.upstreamAuth ?? down.auth,
  };
}

export function nativeGeneration(
  mode: Mode,
  api: Interface,
  item: Generation,
): Pair {
  const down = generationRequest(mode, api, item);
  const up = providerRequest(down, api);
  return same(
    down,
    generationReply(mode, api, item),
    mode === "json" ? undefined : item.gate,
    up,
  );
}

export function noUpstream(
  key: string,
  client: Request,
  expected: Reply,
): Step[] {
  return [
    { op: "send", key, client },
    { op: "check", key, expected, control: "rejected" },
    { op: "quiet", ms: 30, side: "provider" },
  ];
}

/**
 * Keeps an authored case whose feature the gateway leaves out on purpose. Every request must get the
 * refusal, and none may reach the provider. Unwrap the case once the feature exists.
 */
export function unimplemented(
  spec: Specimen,
  refusal: Reply,
  reason: string,
): Specimen {
  const steps = spec.steps.flatMap((step) =>
    step.op === "send" ? noUpstream(step.key, step.client, refusal) : [],
  );
  return { ...spec, steps, unimplemented: reason };
}
