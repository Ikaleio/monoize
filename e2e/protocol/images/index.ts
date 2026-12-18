import type { Plan } from "../examples";
import { googleImages } from "./banana";
import { imageBridges } from "./bridges";
import { codexImages } from "./codex";
import { edits } from "./editing";
import { imageGateways } from "./gateways";
import { generations } from "./generation";
import { alternateGoogle } from "./google-apis";
import { grokImages } from "./grok";
import { hostedImages } from "./hosted";
import { imagen } from "./imagen";
import { replicate } from "./replicate";
import { openRouterImages } from "./router";
import { routerTools } from "./router-tool";
import { specialFormats } from "./special";

export function* directImages(): Plan {
  yield* generations();
  yield* edits();
  yield* specialFormats();
  yield* codexImages();
  yield* hostedImages();
}
export function* googlePictures(): Plan {
  yield* googleImages();
  yield* alternateGoogle();
  yield* imagen();
}
export function* imageProviders(): Plan {
  yield* openRouterImages();
  yield* routerTools();
  yield* imageGateways();
  yield* grokImages();
  yield* replicate();
}
export { imageBridges };
