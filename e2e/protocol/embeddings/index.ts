import type { Plan } from "../examples";
import { openAIEmbeddings } from "./openai";
import { embeddingProviders } from "./providers";
import { googleEmbeddings } from "./google";
import { embeddingJobs } from "./jobs";
import { embeddingConversions } from "./bridge";

export function* embeddings(): Plan {
  yield* openAIEmbeddings();
  yield* embeddingProviders();
  yield* googleEmbeddings();
  yield* embeddingJobs();
  yield* embeddingConversions();
}
