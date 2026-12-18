# Image generation and editing

Source snapshot 2026-12-18. Check the model profile and the endpoint separately.
An image can be an input part, an output part, a hosted tool result, binary multipart data, a signed URL or an asynchronous prediction.
For opaque media, compare decoded bytes, MIME, order, purpose and references. Compare markup and masks separately.
Do not perform a real image generation, edit, upload or remote fetch.

## OpenAI Images and hosted generation

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| img.generate | json+sse | [Generate][gen] | Preserve prompt, model, size, n, quality, background, moderation, safety identifier and legacy user. Include omitted, explicit auto and allowed null settings. |
| img.quality | json+sse | [Guide][guide] | Keep 2.6 complexity independent from render quality. Exercise Sunburst and Flare, xhigh and max, and the supported basic qualities. |
| img.raster | json+sse | [Generate][gen] | Exercise PNG, WebP and JPEG, compression 0 and 100, supported transparency, ordered multiple results, dimensions, selected model and input/output usage breakdown. |
| img.size | json+sse | [Generate][gen] | Cover named and custom dimensions, multiples of 16, aspect and pixel limits, 1–10 outputs, prompt and identifier limits, invalid combinations and structured errors. |
| img.legacy | json | [Generate][gen] · [Variation][var] | Keep retired DALL·E URL or Base64, revised prompt, style, standard or HD and older size controls. Exercise the current rejection on GPT Image. |
| img.variation | json | [Variation][var] | Send a square PNG as multipart with count, size, user and response format. Exercise the historical success shape and current HTTP 410. Do not invent a prompt. |
| img.edit.json | json+sse | [Edit][edit] | Use 1–16 ordered `images` with HTTPS, data URL or file ID. Preserve mixed references, matching mask source, old input fidelity and modern omissions. |
| img.edit.multipart | json+sse | [Guide][guide] · [Multipart][mp] | Exercise one `image` and repeated `image[]` fields, names, filenames, bytes, media type, relative image order, string controls and one optional PNG mask. |
| img.edit.mask | json+sse | [Guide][guide] | Apply alpha mask semantics to the first source. Keep transparent pixels, first-image dimensions and format. Exercise missing, duplicate and incompatible masks. |
| img.edit.markup | json+sse | [Edit][edit] | Use a transparent markup overlay matching the first source. Cover file ID, URL, inline and multipart. Reject simultaneous mask, invalid dimensions and opaque markup. |
| img.edit.errors | json+sse | [Edit][edit] | Cover empty and 17-image lists, mixed reference fields, invalid file, unsupported MIME, malformed multipart, removed options and item-specific provider errors. |
| img.svg | json | [Guide][guide] | Generate and edit SVG with raster input, one result, optional author and effort, nested multipart names, UTF-8 XML bytes and separate svg_usage. |
| img.gif | json | [Guide][guide] | Generate and edit GIF with top-level frame count, frame duration and size. Preserve requested delay before encoder rounding. Cover 2 and 16 frames. |
| img.nonstream.formats | json+sse | [Guide][guide] | Reject streaming, partial delivery and compression on SVG or GIF. Reject multiple SVG outputs and out-of-range frame controls. |
| img.stream.generate | sse | [Generation events][ge] | Preserve `image_generation.partial_image` indexes and bytes ahead of a withheld completed image. Check terminal usage and metadata. |
| img.stream.edit | sse | [Edit events][ee] | Preserve `image_edit.partial_image` and `image_edit.completed` under JSON and multipart input. Check the correct event namespace and count. |
| img.stream.count | sse | [Generate][gen] · [Edit][edit] | Exercise partial_images 0–3, early final delivery, fewer previews than requested and failure after a preview. A final-only stream proves framing only. |
| img.response.tool | json+sse+ws | [Tool][tool] · [Create][resp] | Preserve selected model, generation, edit or auto action, tool choice, raster controls, mask by file or URL and partial count. |
| img.response.output | json+sse+ws | [Create][resp] · [Events][re] | Keep mixed text and image_generation_call order, revised prompt, action, dimensions, background, format, result, status, tool usage and approval-independent IDs. |
| img.response.special | json+sse+ws | [Create][resp] | Preserve SVG author usage and frame options for hosted GIF output where supported. Keep a failed tool and null result inside a successful outer response. |
| img.response.edit | json+sse+ws | [Tool][tool] | Request a follow-up edit using previous_response_id, an item reference or a fully replayed history. Keep source selection and media order. |
| img.response.stream | sse+ws | [Events][re] | Preserve in_progress, generating, partial_image and completed events, partial_image_b64 and output IDs. Do not count progress as delivered media. |
| img.codex | json | [Client][cb] · [Structs][ci] | Preserve OAuth image paths, gpt-image-2, auto size and quality, absent n, background, JSON edit references and GIF controls. |
| img.codex.headers | json | [Endpoint][ce] | Keep originator, image turn ID and turn metadata. Distinguish image request ID from outer request ID on success and failure. Preserve generation_id and image_metadata. |

## Gemini and Imagen

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| img.gemini.generate | json+sse+array | [Images][gg] | Exercise image-only and mixed modalities, aspect, model-dependent 512 to 8K image size, generation controls, multiple images, MIME and usage. |
| img.gemini.edit | json+sse+array | [Images][gg] | Preserve interleaved text with 1–14 references, including URI and inline data. Keep model history with text, image and thought signatures in their original parts. |
| img.gemini.signature | json+sse+array | [Images][gg] | Keep visual thoughts separate from output. Preserve the first ordinary pre-image text signature and each generated image signature. |
| img.gemini.alpha | json+sse+array | [Nano Banana 3][nb] | Preserve transparent RGBA output and alpha-preserving edits, ordered layers, segmentation outputs and dense perception maps. |
| img.gemini.mask | json+sse+array | [Images][gg] | Use v1beta imageMetadata BASE_IMAGE and MASK. Keep a matching binary PNG with white editable area on a 512px or larger base within the model limits. Reject incompatible tags or dimensions. |
| img.gemini.upscale | json+sse+array | [Images][gg] | Preserve UPSCALE with no prompt or aspect ratio and explicit target size, minimum input constraints and image-only output. |
| img.gemini.svg | json+sse+array | [Images][gg] | Exercise single-turn SVG_LAYERING with text and no tools. Preserve both editable SVG output and PNG preview. |
| img.gemini.grounding | json+sse+array | [Images][gg] | Preserve video references, Google web or image search, grounding metadata, search URLs and model-specific thinking levels. |
| img.gemini.compat | json | [OpenAI format][ggc] | Preserve Google image extensions under extra_body, candidate configuration, aspect, tools and safety settings. Keep the Base64 result shape. |
| img.gemini.interaction | json+sse | [Interactions][ix] · [Stream][ixs] | Preserve image generation, previous interaction edits, MIME, ordered steps, signatures and real image deltas. |
| img.vertex | json+sse+array | [Vertex][vertex] | Preserve custom WxH sizes without aspect ratio, outputConfig.outputUriPrefix, per-part GCS file URIs and inline text. |
| img.imagen.operations | json | [SDK][gensdk] | Preserve separate publisher upscaling, recontextualization and segmentation prediction payloads, including model-specific configuration and output types. |
| img.imagen | json | [Predict][pred] · [SDK][gensdk] | Preserve publisher prediction instances, generation parameters, raw and mask reference images, edit mode, negative prompt, safety options, inline bytes, storage URI and filtered output. |

## Chat images and other HTTP profiles

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| img.chat.router | json+sse | [Router][orapi] · [SDK][orch] | Preserve modalities, image_config, aspect, size and ordered Chat images under message.images or delta.images. Include text and image-only responses. |
| img.chat.vercel | json+sse | [Vercel][vimage] | Preserve assistant text and separate images, data URLs and image-free fallback. Stream real image entries before the last event. |
| img.vercel | json | [Vercel][vimage] | Preserve provider-specific generation controls, metadata, single and repeated multipart edits, masks and JSON URL references. Reject unsupported file IDs. |
| img.router.request | json+sse | [Router][or] | Preserve `/images` model, size or resolution and aspect, n, seed, quality, transparency, format, compression, routing, metadata and session controls. |
| img.router.edit | json+sse | [Router][or] | Preserve input_references, markup, reference order, provider options, layer data, media type and signed URL expiry. Cover nonstreaming fallback separately. |
| img.router.stream | sse | [Router][or] | Keep unnamed data events for partial and complete output, usage with cost, media type, in-band errors and [DONE]. Omit partial_images. A GPT Image session can send only keepalives and a final event. |
| img.router.text | sse | [Schema][orapi] | Retain SVG text_chunk events and the content, reasoning or draft phase. Count only renderable content as a visible image increment. |
| img.router.job | json | [Jobs][or] | Preserve async creation, 202, polling, pending, in_progress, completed or failed, generation and job IDs, signed URLs, expiration and cost. |
| img.azure | json+sse | [Azure][azure] | Preserve deployment paths, api-version, PNG or JPEG inputs, mask, partial renders and unsupported WebP errors. |
| img.grok | json | [Grok][grok] | Exercise generation, single image or images array, URL, image_url alias and file IDs, aspect, resolution, delivery, MIME, upload targets and storage controls. |
| img.grok.defer | json | [Grok][grok] | Exercise deferred generation and edits, request ID, polling, eventual result and structured error. |
| img.replicate.create | json | [Predictions][rep] · [HTTP][raw] | Use official model, pinned version and deployment routes, input, webhooks, filtered events, synchronous wait and independent cancellation deadline. |
| img.replicate.state | json | [Predictions][rep] | Preserve incomplete synchronous responses and polling. Distinguish starting, processing, succeeded, failed, canceled and aborted. Preserve metrics, IDs, logs and URL fields. |
| img.replicate.flux | json | [Flux][flux] · [Kontext][kontext] · [Flux 2][flux2] | Distinguish image_prompt, input_image and input_images. Preserve scalar URI, seed, size or resolution, aspect, format, safety and quality. |
| img.replicate.google | json | [Banana][banana] · [Banana 3][banana3] | Preserve image_input arrays, resolution, match_input_image, safety and fallback options or transparent_background and thinking_level. |
| img.replicate.openai | json | [GPT Image][repai] | Preserve input_images, number_of_images, quality and output options. Distinguish ordered URL arrays from single-string predictions. |
| img.replicate.events | sse | [Streaming][reps] | Exercise the optional stream URL contract with a stream-capable control. Preserve event IDs, early output, error and done reasons. Polling cannot prove media streaming. |

## Cross-format image contracts

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| img.cross.create | json+sse | [Guide][guide] · [Tool][tool] · [Images][gg] · [Router][or] | Translate prompt, image count, size, aspect, quality and actual bytes between compatible generation formats. Check response shape, MIME and usable increments. |
| img.cross.edit | json+sse | [Edit][edit] · [Images][gg] · [Router][or] | Translate ordered reference images, binary forms and latest edit instruction. Preserve alpha versus binary-mask semantics. Never discard a requested mask or markup silently. |
| img.cross.replicate | json | [Predictions][rep] · [Images][gg] | Translate the selected model's request and retrieve its ordered results. Preserve polling and error semantics. Never substitute a generated URL for requested bytes. |
| img.cross.unsupported | json+sse | [Guide][guide] · [Messages][msg] | Require an explicit failure for an unrepresentable image operation. Do not report a Markdown link, heartbeat or a single final response as an image preview. |

[vertex]: https://docs.cloud.google.com/gemini/platform/models/capabilities/image-generation
[azure]: https://learn.microsoft.com/en-us/azure/foundry/openai/how-to/dall-e
[gen]: https://developers.openai.com/api/reference/resources/images/methods/generate
[edit]: https://developers.openai.com/api/reference/resources/images/methods/edit
[var]: https://developers.openai.com/api/reference/resources/images/methods/create_variation
[guide]: https://developers.openai.com/api/docs/guides/image-generation
[mp]: https://www.rfc-editor.org/rfc/rfc7578
[ge]: https://developers.openai.com/api/reference/resources/images/generation-streaming-events
[ee]: https://developers.openai.com/api/reference/resources/images/edit-streaming-events
[tool]: https://developers.openai.com/api/docs/guides/tools-image-generation
[resp]: https://developers.openai.com/api/reference/resources/responses/methods/create
[re]: https://developers.openai.com/api/reference/resources/responses/streaming-events
[cb]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/ext/image-generation/src/backend.rs
[ci]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/images.rs
[ce]: https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/codex-api/src/endpoint/images.rs
[gg]: https://aistudio.google.com/docs/image-generation?generate-content=true
[nb]: https://aistudio.google.com/docs/models/gemini-nano-banana-3
[ggc]: https://aistudio.google.com/docs/openai
[ix]: https://aistudio.google.com/docs/image-generation
[ixs]: https://aistudio.google.com/docs/streaming
[pred]: https://docs.cloud.google.com/gemini-enterprise-agent-platform/reference/rest/v1/projects.locations.endpoints/predict
[gensdk]: https://www.npmjs.com/package/@google/genai/v/3.11.1
[or]: https://openrouter.ai/docs/guides/overview/multimodal/image-generation
[orapi]: https://openrouter.ai/openapi.json
[orch]: https://github.com/OpenRouterTeam/ai-sdk-provider/blob/7a235a4cad7624ed60db913b96f5f0f6bd8c8d33/src/chat/index.ts#L1248-L1259
[vimage]: https://vercel.com/docs/ai-gateway/modalities/image-generation/openai
[grok]: https://docs.grok.com/developers/rest-api-reference/inference/images
[rep]: https://replicate.com/docs/topics/predictions/create-a-prediction
[raw]: https://api.replicate.com/openapi.json
[reps]: https://replicate.com/docs/topics/predictions/streaming
[flux]: https://replicate.com/black-forest-labs/flux-1.1-pro/api/schema
[flux2]: https://replicate.com/black-forest-labs/flux-2-pro/api/schema
[kontext]: https://replicate.com/black-forest-labs/flux-kontext-pro/api/schema
[banana]: https://replicate.com/google/nano-banana-pro/api/schema
[banana3]: https://replicate.com/google/nano-banana-3/api/schema
[repai]: https://replicate.com/openai/gpt-image-2/api/schema
[msg]: https://platform.claude.com/docs/en/api/messages/create
