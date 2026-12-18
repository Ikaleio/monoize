# Antigravity request profiles and Google WebSocket encoding

The official executable and release sources are in [clients.md](clients.md).
Use the [ProtoJSON mapping](https://protobuf.dev/programming-guides/json/) for the descriptors.
The local 1.5.20 archive supplies old client request shapes only. It supplies no reusable credentials, user text or standard answer.
Use the endpoint and payload types in [Google CLI 1.5.32][agy] for optional messages.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| agy.profiles | sse | [CLI client][agy] · [1.5.20](clients.md) | Preserve request IDs, CLI trajectory source, placeholder model enum, decimal session IDs, signed history and differences between the request SKU and response model version. |
| agy.signals | json+sse | [CLI][agy] · [Metadata descriptor](clients.md) | Preserve remote context, safety verdicts, classifier scores, billable usage and debug routing within the native envelope. Do not promote them to model output. |
| gem.live.binary | ws | [Google SDK][sdk] · [Live][live] | Preserve UTF-8 JSON in binary WebSocket messages. Recognize valid audio in serverContent.modelTurn. Separate 1007 invalid arguments, 1008 policy and 1011 provider failures. |

The older consumer request profiles use the following labels and model settings.
All private identifiers and timestamps in the transcripts are invented.

| Requested model | model_enum | Agent thinking | Agent maxOutputTokens |
| --- | --- | --- | ---: |
| gemini-4-neon-high | MODEL_PLACEHOLDER_M532 | HIGH | 262144 |
| gemini-3.8-flash-low | MODEL_PLACEHOLDER_M320 | LOW | 65536 |
| gemini-3.5-flash-lite | MODEL_PLACEHOLDER_M198 | LOW | 65535 |

The Google SDK handles binary JSON through Blob.text or TextDecoder in dist/node/index.mjs:25747–25768.
The Live Interactions API can echo a user step. Use output.audio.append on its named track as the audio witness.

[agy]: https://antigravity.google/docs/changelog/
[sdk]: https://www.npmjs.com/package/@google/genai/v/3.11.1
[live]: https://aistudio.google.com/api-reference/live
