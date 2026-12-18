import { jevDecisions } from "./jev";
import { ollamaDecisions } from "./ollama";
import { hostedDecisions } from "./hosted";
import { googleDecisions } from "./google";
import { vercelDecisions } from "./vercel";
import { routerDecisions } from "./router";
import { routerMedia } from "./router-media";
import { routerValues } from "./router-values";
import { decisionBridges } from "./bridge";
import type { Plan } from "../examples";
import { lunaDecisions } from "./luna";

export function* decisions(): Plan {
  yield* lunaDecisions();
  yield* jevDecisions();
  yield* ollamaDecisions();
  yield* hostedDecisions();
  yield* googleDecisions();
  yield* vercelDecisions();
  yield* routerDecisions();
  yield* routerMedia();
  yield* routerValues();
  yield* decisionBridges();
}
