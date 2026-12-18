# Decision protocols

Source snapshot 2026-12-18. These are synchronous HTTP contracts. Transport names refer to the reply. One shared input can have many independent questions.
Do not turn a batch into a conversation. Preserve the precision in the received probability distribution.
The same path can select different schemas at different providers.

## Native contracts

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.luna.input | json | [Luna][oa] | Accept a string or an ordered item array, including a single message in an array. Keep system, developer, user and assistant roles, including phase, output text and refusal. |
| dec.luna.parts | json | [Luna][oa] | Keep text, JSON objects and object arrays, URL images and inline images. Cover low, high, auto and original detail. Include question-specific parts. |
| dec.luna.history | json | [Luna][oa] | Keep function and custom tool calls, IDs, status, namespaces and matching string or multimodal outputs in order. |
| dec.luna.predicate | json | [Guide][od] | Preserve anonymous and named predicates, null answer names, probability endpoints and fractional values. |
| dec.luna.choice | json | [Luna][oa] | Keep 2–255 unique string or Boolean values, optional descriptions, winner, confidence and typed probability entries. |
| dec.luna.score | json | [Guide][od] | Keep 2–10 ordered labels and optional descriptions, fractional score, zero-based values, probability labels and separate confidence. |
| dec.luna.mixed | json | [Luna][oa] | Match the answer array by position. Preserve sibling successes when one question receives a refusal. Exercise 1 and 400 questions. |
| dec.luna.cache | json | [Guide][od] | Carry safety identifier, key, implicit or explicit mode, 30m TTL and part breakpoints. Keep cached and written counts inside input usage. Preserve reasoning and totals. |
| dec.luna.boundaries | json | [Luna][oa] | Bound JSON depth, value count and compact UTF-8 bytes at 32, 10000 and 256 KiB. Exercise 0, 4 and 5 cache marks and identifier limits. |
| dec.luna.limits | json | [Luna][oa] | Exercise invalid cardinalities, duplicate choices, invalid JSON shape, oversized JSON, unsupported file input and invalid question media. Keep structured errors. |
| dec.jev.state | json | [TypeSafe][ts] | Send string, object and list state. Keep opaque question keys, structured instructions and criteria, explicit nulls and billable input/output counts. |
| dec.jev.noul | json | [Noul][noul] | Exercise absent, one-sided and two-sided true/false criteria. Preserve the probability, including zero. |
| dec.jev.choice | json | [TypeSafe][ts] | Keep 1–255 keyed options, null descriptions, selected key, confidence and probability map. |
| dec.jev.score | json | [Score][score] | Cover 1–10 levels per the schema. Preserve the expected value, distribution, confidence and zero-based legend. |
| dec.jev.assets | json | [TypeSafe][ts] | Exercise asset placeholders in state, instructions and criteria. Preserve image type, PNG, JPG and JPEG bytes and the image opt-in header. |
| dec.jev.box | json | [Box][box] | Mix box and decision questions. Retain normalized edges and nullable confidence. Preserve the image and long-context opt-in headers. |
| dec.jev.multipart | json | [TypeSafe][ts] | Require a JSON part named `request` first. Match `asset.part` to the file part name, independently of the placeholder. Prefer the part over inline data. |
| dec.jev.imageLimits | json | [Images][img] | Keep placeholders in legends. Exercise repeated values, unresolved placeholders, 280–1568 pixels per side and the 16 MiB file and 32 MiB body limits. |
| dec.jev.encoding | json | [Errors][err] | Exercise gzip, x-gzip and zstd, damaged or multiple encodings, UTF-8 and 64-level nesting. Keep 413, 415, 429 and 529 distinct. |
| dec.jev.errors | json | [TypeSafe][ts] | Preserve 400 detail and 422 validation locations. Exercise invalid asset bindings, question types and missing image opt-in. |
| dec.clef.images | json | [Ollama][clef] | Keep the ordered top-level raw Base64 PNG, JPEG and WebP images on the Clef variant. |
| dec.clef.local | json | [Ollama][local] | Keep WAV in the media array on audio models, duration and numeric keep-alive values. Distinguish local and cloud limits, ordered ties and invalid data URLs. |
| dec.hosted.answers | json | [Hosted][so] | Cover native and adapted answers, optional distributions, rounding, warnings, typed image inputs and response mode. Keep omitted fields absent. |
| dec.hosted.fields | json | [Hosted][so] | Preserve text, number, date, time, datetime, duration, list, estimate and forecast fields. Keep reference date, options, nulls, truncation and usage. |
| dec.hosted.idempotency | json | [Hosted][so] | Send the key only to the hosted interface. Preserve replay, conflict, expiry, request IDs, rate limits, retry time and error source. |
| dec.router.system | json | [Router][or] | Exercise `/systemone` asset maps, routing and session controls, evidence spans and paths, native sources, refusal, citations, cached usage and cost. |
| dec.router.decisions | json | [Router][or] | Exercise the keyed `/decisions` variant. Cover predicate, extraction, multi-value extraction, state text, reference date and forecast. |
| dec.router.extraction | json | [Extraction][extr] | Preserve optional state, file assets, masked nulls, guesses, spans, units, quantiles and step forecasts. Cover the alpha alias and extra usage fields. |
| dec.vercel.luna | json | [Vercel Decisions][vc] | Keep typed array order, restricted inputs, optional confidence, unique names, string/Boolean collisions, providerOptions and provider_metadata. |
| dec.vercel.system | json | [Vercel TypeSafe][vt] | Preserve the `/typesafe/v1/systemone` path, state, keyed questions and usage. Keep primary and final model headers, including encoded triggering questions. |
| dec.vercel.legacy | json | [Vercel migration][vm] | Keep deprecated `/v1/evaluate` Boolean identifiers, probabilities and camel-case usage separate from the current Decisions route. |
| dec.gemini.keys | json | [Google][gg] | Exercise `/v1beta/decisions` string, content and content-array input. Keep the keyed answers for 1–1000 questions and text-only instructions. |
| dec.gemini.calibration | json | [Google guide][gd] | Exercise both generations. Preserve the wider Decision 2 probability range, true/false descriptions, choice ties, fractional score, legend and model-specific confidence. |
| dec.gemini.media | json | [Google][gg] | Keep inline and URI media, image resolution, PDF pages, audio, video offsets and modality usage with zero output tokens. |
| dec.gemini.limits | json | [Google guide][gd] | Exercise 255 options and levels, key lengths, prohibited question media, invalid keys and safety failures. Distinguish blocked prompt feedback from HTTP errors. |

## Translation requirements

These rows specify interoperability policy. Each provider specifies only its own side of the exchange.
Keep the question text and evidence unambiguous when a source has richer data. Do not infer a decision from a missing value.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.cross.common | json | [Luna][oa] · [TypeSafe][ts] · [Google][gg] | Translate predicate/noul, choice and score in both directions between every pair. Retain input, answer identity, confidence where available and usage. |
| dec.cross.order | json | [Guide][od] · [Score][score] | Restore request order from a permuted answer map. Distinguish anonymous names and Boolean values from strings. Preserve zero-based fractional score semantics. |
| dec.cross.context | json | [Luna][oa] · [Ollama][clef] | Preserve structured evidence and inline media across compatible shapes. Keep question-specific information bound to its question. |
| dec.cross.loss | json | [Box][box] · [Luna][oa] · [Google guide][gd] | Reject unrepresentable box requests, unsafe key collisions and missing answers. Never substitute a numerical result for refusal. |

[oa]: https://developers.openai.com/api/reference/resources/decisions/methods/create
[od]: https://developers.openai.com/api/docs/guides/decisions
[ts]: https://api.typesafe.ai/openapi.json
[vc]: https://vercel.com/docs/ai-gateway/sdks-and-apis/openai-decisions
[vt]: https://vercel.com/docs/ai-gateway/sdks-and-apis/typesafe
[vm]: https://vercel.com/docs/ai-gateway/modalities/decision
[img]: https://docs.typesafe.ai/images
[err]: https://docs.typesafe.ai/api/errors
[extr]: https://openrouter.ai/docs/guides/features/decisions
[local]: https://docs.ollama.com/api/systemone
[box]: https://docs.typesafe.ai/primitives/box
[noul]: https://docs.typesafe.ai/primitives/noul
[score]: https://docs.typesafe.ai/primitives/score
[clef]: https://ollama.com/library/clef
[so]: https://system-one.dev/openapi.json
[or]: https://openrouter.ai/openapi.json
[gg]: https://aistudio.google.com/api-reference/decisions/create-decision
[gd]: https://aistudio.google.com/docs/decisions-api
