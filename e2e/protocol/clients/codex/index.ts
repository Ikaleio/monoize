import type { Plan } from "../../examples";
import { codexFailures } from "./errors";
import { codexEvents } from "./events";
import { codexHeaders } from "./headers";
import { codexHistory } from "./history";
import { privateResults } from "./private";
import { codexReasoning } from "./reasoning";
import { codexSession } from "./session";

export function* codex(): Plan {
  yield* codexHeaders();
  yield* codexReasoning();
  yield* codexHistory();
  yield* privateResults();
  yield* codexEvents();
  yield* codexSession();
  yield* codexFailures();
}
