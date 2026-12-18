import type { Plan } from "../examples";
import { actionsAndExecution } from "./actions";
import { longDecode } from "./continuation";
import { functionCases } from "./functions";
import { generation } from "./generation";
import { grounding } from "./grounding";
import { interactions } from "./interactions";
import { googleJobs } from "./jobs";
import { liveSessions } from "./live";
import { liveInteractions } from "./live-interactions";
import { mediaCases } from "./media";
import { music } from "./music";
import { geminiReasoning } from "./reasoning";
import { geminiSpeech } from "./speech";

export function* googleContent(): Plan {
  yield* generation();
  yield* geminiReasoning();
  yield* longDecode();
  yield* mediaCases();
  yield* functionCases();
  yield* grounding();
  yield* actionsAndExecution();
  yield* geminiSpeech();
  yield* music();
  yield* googleJobs();
}

export { interactions };
export function* googleLive(): Plan {
  yield* liveSessions();
  yield* liveInteractions();
}
