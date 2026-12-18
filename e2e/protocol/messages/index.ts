import type { Plan } from "../examples";
import { clientTools } from "./client-tools";
import { compaction } from "./compaction";
import { controls } from "./controls";
import { execution } from "./execution";
import { fallback } from "./fallback";
import { media } from "./media";
import { operations } from "./operations";
import { serverTools } from "./server";
import { messageStreams } from "./stream";
import { thinking } from "./thinking";
import { threads } from "./threads";
import { toolsets } from "./toolsets";

export function* messages(): Plan {
  yield* controls();
  yield* media();
  yield* operations();
  yield* thinking();
  yield* clientTools();
  yield* toolsets();
  yield* serverTools();
  yield* execution();
  yield* compaction();
  yield* fallback();
  yield* threads();
  yield* messageStreams();
}
