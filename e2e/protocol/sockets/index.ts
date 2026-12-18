import type { Plan } from "../examples";
import { incrementalSessions } from "./automatic";
import { buffers } from "./buffers";
import { dialects } from "./dialects";
import { injections } from "./inject";
import { mux } from "./multiplex";
import { standardSocket } from "./standard";
import { steering } from "./steer";
import { transportCases } from "./transport";
import { vercelSockets } from "./vercel";

export function* webSockets(): Plan {
  yield* standardSocket();
  yield* mux();
  yield* steering();
  yield* injections();
  yield* buffers();
  yield* vercelSockets();
  yield* transportCases();
  yield* dialects();
  yield* incrementalSessions();
}
