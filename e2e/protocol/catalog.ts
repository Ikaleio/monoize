import type { Plan } from "./examples";
import { edges } from "./chat/edges";
import { modelProfiles } from "./chat/models";
import { qwen } from "./chat/qwen";
import { gateways } from "./chat/gateways";
import { adapters } from "./chat/adapters";
import { compatibility } from "./chat/compatibility";
import { deepseek } from "./chat/deepseek";
import { openai } from "./chat/openai";
import { chatMedia } from "./chat/media";
import { chatTools } from "./chat/tools";
import { antigravity } from "./clients/agy";
import { codex } from "./clients/codex";
import { claudeWire } from "./clients/claude";
import { claudeChecks } from "./clients/claude-review";
import { claudeState } from "./clients/claude-state";
import { googleContent, googleLive, interactions } from "./gemini";
import {
  directImages,
  googlePictures,
  imageProviders,
  imageBridges,
} from "./images";
import { decisions } from "./decisions";
import { embeddings } from "./embeddings";
import { messages } from "./messages";
import { sharedResponses } from "./responses";
import { webSockets } from "./sockets";
import { interoperability } from "./grid/operations";

/** Generate one transcript at a time so boundary cases do not accumulate in memory. */
export const suites: Record<string, () => Plan> = {
  grid: interoperability,
  embeddings,
  decisions,
  images: directImages,
  "google-images": googlePictures,
  "image-providers": imageProviders,
  "image-bridges": imageBridges,
  gemini: googleContent,
  interactions,
  live: googleLive,
  agy: antigravity,
  messages,
  responses: sharedResponses,
  ws: webSockets,
  codex,
  claude: function* () {
    yield* claudeWire();
    yield* claudeChecks();
    yield* claudeState();
  },
  deepseek,
  compatibility,
  adapters,
  qwen,
  models: modelProfiles,
  gateways,
  chat: function* () {
    yield* openai();
    yield* chatMedia();
    yield* chatTools();
    yield* edges();
  },
};
