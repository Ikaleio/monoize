import type { Plan } from "../../examples";
import { cloudBridge } from "./bridge";
import { privateContent } from "./content";
import { agentRequests } from "./observed";
import { serviceCases } from "./service";

export function* antigravity(): Plan {
  yield* agentRequests();
  yield* serviceCases();
  yield* privateContent();
  yield* cloudBridge();
}
