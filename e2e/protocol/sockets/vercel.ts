import {
  check,
  close,
  closed,
  inspect,
  live,
  offer,
  ping,
  quiet,
  send,
  ws,
  type Pair,
  type Step,
} from "../contract";
import { type Plan, same } from "../examples";
import { outputMessage, respond, responses } from "../fixtures/responses";
import { exchange } from "../output";
import { ask, input, timed, user } from "../responses/common";
import {
  chain,
  create,
  main,
  make,
  miss,
  problem,
  socketCase,
  socketPair,
  standard,
} from "./common";

const model = "openai/gpt-6-astra";
const later = "openai/gpt-6.1-sol";
const unsupported = "anthropic/claude-sonnet-4.5";
const cap = "ws.vercel";

function end(code: number, name = main): Step[] {
  return [
    close("provider", name, code),
    closed("client", name, code),
    quiet("provider"),
  ];
}

function closedWithoutError(key: string, pair: Pair, code: number) {
  return [
    send(key, pair.client),
    inspect(key, pair.upstream),
    offer(key, ws()),
    ...end(code),
    check(key, ws(), "rejected"),
  ];
}

function frameWithBytes(size: number) {
  const body = ask({ store: false, input: "港" }, model);
  const shape = JSON.stringify({ type: "response.create", ...body });
  const suffix = "x".repeat(size - Buffer.byteLength(shape));
  return { ...body, input: "港" + suffix };
}

function* limits(): Plan {
  const target = standard(model);
  for (const bytes of [(8 << 20) - 1, 8 << 20]) {
    const wire = respond(frameWithBytes(bytes), ["At the", " limit."], {
      id: "resp_large",
    });
    const pair = socketPair(wire);
    pair.upstream.maxMessageBytes = 8 << 20;
    // Sources checked 2026-12-18 · ws.vercel
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/responses/websockets
    yield chain("vercel/sent-" + bytes, cap, target, [pair]);
  }
  for (const bytes of [(4 << 20) - 1, 4 << 20]) {
    const reply = respond(
      ask({ store: false }, model),
      ["Board", " received."],
      { id: "resp_padded" },
    );
    reply.events = reply.events.map((event) => {
      if (event.delta !== "Board") return event;
      const size = Buffer.byteLength(
        JSON.stringify({ ...event, obfuscation: "" }),
      );
      return { ...event, obfuscation: "x".repeat(bytes - size) };
    });
    const pair = socketPair(reply);
    pair.expected.maxMessageBytes = 4 << 20;
    // Sources checked 2026-12-18 · ws.vercel
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/responses/websockets
    yield chain(
      "vercel/received-" + bytes,
      cap,
      target,
      [pair],
      "The padded delta tests the event byte limit. Only its text counts as output.",
    );
  }
  const large = create(frameWithBytes((8 << 20) + 1));
  // Sources checked 2026-12-18 · ws.vercel
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/responses/websockets
  yield socketCase(
    "vercel/oversize",
    cap,
    target,
    closedWithoutError("tooLarge", same(large, ws()), 1009),
    "The mock enforces a size limit on the compact UTF-8 client frame. It sends a close without a JSON error.",
  );
  for (const code of [1001, 1011, 4402]) {
    // Sources checked 2026-12-18 · ws.vercel
    // https://vercel.com/docs/ai-gateway/sdks-and-apis/responses/websockets
    yield socketCase(
      "vercel/close-" + code,
      cap,
      target,
      [
        ...exchange("open", make("initial", {}, {}, 0, model)),
        ping("provider", main),
        ...end(code),
      ],
      "The server supplies the close after a completed response. No wall-clock wait or billing is involved.",
    );
  }
}

export function* vercelSockets(): Plan {
  const target = standard(model);
  const start = make("priced", {}, { service_tier: "ultrafast" }, 0, model);
  const second = make(
    "priority",
    {},
    { service_tier: "priority", previous_response_id: "resp_priced" },
    1,
    model,
  );
  const other = make("switch", {}, {}, 2, later);
  // Sources checked 2026-12-18 · ws.vercel
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/responses/websockets
  yield socketCase(
    "vercel/pinned",
    cap,
    { ...target, models: { [later]: later } },
    [
      ...exchange("first", start),
      ...exchange("second", second),
      ...closedWithoutError("model", other, 1008),
    ],
    "A valid second model on the same connection is a policy close. This branch sends no error event.",
  );
  const denied = create(ask({ store: false }, unsupported));
  const error = problem(
    null,
    "model",
    "Model " + unsupported + " is not available over WebSocket",
  );
  // Sources checked 2026-12-18 · ws.vercel
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/responses/websockets
  yield socketCase("vercel/non-openai", cap, standard(unsupported), [
    ...exchange(
      "unsupported",
      same(denied, ws(error), { control: "rejected" }),
    ),
    ...end(1008),
  ]);
  const breakChain = timed(
    responses(
      input(
        [user("Continue.")],
        { store: false, previous_response_id: "resp_priced" },
        model,
      ),
      [
        outputMessage(["An earlier", " part."], "msg_interrupted", {
          status: "incomplete",
        }),
      ],
      live("earlier", "part."),
      {
        id: "resp_v_failed",
        status: "failed",
        common: { previous_response_id: "resp_priced" },
        error: { code: "server_error", message: "Provider stopped." },
      },
    ),
    1,
  );
  // Sources checked 2026-12-18 · ws.vercel live.failure
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/responses/websockets
  // https://developers.openai.com/api/docs/guides/error-codes
  // https://platform.claude.com/docs/en/build-with-claude/streaming
  yield socketCase("vercel/failed-chain", cap + " live.failure", target, [
    ...exchange("before", start),
    ...exchange("failed", socketPair(breakChain)),
    ...exchange("stale", miss("priced", {}, {}, model)),
    ...end(1011),
    ...exchange(
      "new",
      make(
        "fresh",
        { socket: "new" },
        { previous_response_id: null },
        2,
        model,
      ),
    ),
  ]);
  const newSession = { socket: "post_timeout" };
  // Sources checked 2026-12-18 · ws.vercel
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/responses/websockets
  yield socketCase(
    "vercel/expiry",
    cap,
    target,
    [
      ...exchange("before", start),
      ...end(1001),
      ...exchange("stale", miss("priced", newSession, {}, model)),
      ...end(1011, newSession.socket),
    ],
    "The origin simulates connection expiry. Unstored context does not survive reconnection.",
  );
  const downgraded = "openai/gpt-5.4";
  // Sources checked 2026-12-18 · ws.vercel
  // https://vercel.com/docs/ai-gateway/sdks-and-apis/responses/websockets
  yield chain(
    "vercel/unpriced-tier",
    cap,
    standard(downgraded),
    [
      socketPair(
        respond(
          ask({ store: false, service_tier: "ultrafast" }, downgraded),
          ["Default", " priority."],
          {
            common: { service_tier: "default" },
          },
        ),
      ),
    ],
    "The gateway under test forwards the requested tier. The Vercel origin returns the tier it actually served.",
  );
  yield* limits();
}
