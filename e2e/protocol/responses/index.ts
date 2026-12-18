import type { Plan } from "../examples";
import { actionTools } from "./actions";
import { base } from "./base";
import { responseCache } from "./cache";
import { compaction } from "./compaction";
import { mcpTools } from "./mcp";
import { responseMedia } from "./media";
import { multiAgent } from "./multi";
import { persistentCases } from "./persistent";
import { programCases } from "./program";
import { responseReasoning } from "./reasoning";
import { researchTools } from "./search";
import { responseState } from "./state";
import { responseErrors } from "./terminal";
import { localTools } from "./tools";

export function* sharedResponses(): Plan {
  yield* base();
  yield* responseMedia();
  yield* responseErrors();
  yield* responseState();
  yield* responseReasoning();
  yield* persistentCases();
  yield* responseCache();
  yield* compaction();
  yield* localTools();
  yield* programCases();
  yield* researchTools();
  yield* actionTools();
  yield* mcpTools();
  yield* multiAgent();
}
