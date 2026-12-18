# Google SDK and stream options

Use [@google/genai 3.11.1][npm] for the SDK profile.
The distribution sets GOOGLE_GENAI_API_REVISION in dist/node/index.mjs:11193.
Lines 452–495, 790–805 and 885 define the transport.
The [type declarations][types] define MediaActiveEvent, MediaStandbyEvent, TranscriptEventStart, TranscriptEventDelta, OutputAudioStreamStart and Usage.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| gem.live.sdk | ws | [SDK][npm] · [Live][live] | Preserve the API revision, API key header or query auth_token, media standby and activation, transcript, stream IDs and cumulative duration. |
| gem.interaction.arguments | sse | [Argument streaming][function] | Require true streaming with client functions. Preserve signed calls and incomplete JSON per index. Reject none, hosted tools, MCP and file references. |
| gem.interaction.invalid | json | [Argument streaming][function] · [Get][get] | Retain errors for argument streaming without stream=true and last_event_id without streaming. |

[npm]: https://www.npmjs.com/package/@google/genai/v/3.11.1
[types]: https://unpkg.com/@google/genai@3.11.1/dist/genai.d.ts
[live]: https://aistudio.google.com/docs/live-api/live-interactions#wire-events
[function]: https://aistudio.google.com/docs/function-calling
[get]: https://aistudio.google.com/api-reference/interactions-api/get-interaction-by-id
