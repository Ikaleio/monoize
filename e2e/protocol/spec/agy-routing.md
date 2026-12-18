# Cloud Code and transport conventions

The [Antigravity inventory](clients.md) fixes the provider method and the wrapper. [Google GenerateContent][gen] fixes the public payload.
Use a local path prefix to distinguish the two provider origins in a test environment.
The suffix after the prefix must match the official RPC path. The prefix never belongs to the client request.
The simulated Cloud Code project is `protocol-lab`. All project identifiers and consumer tokens belong to the local fixture.
The standard Gemini target uses no prefix. A Cloud Code target has a `/cloudcode-pa.googleapis.com` base path.
This is a suite routing convention. It does not assert that a given build can select a Cloud Code upstream.
Keep all client, project, entitlement and billing context on its own side during a conversion.
Preserve the public generation payload. Do not copy Google credentials across origins.
Same-provider native scenarios require every envelope field.

The [Google SDK][sdk] in dist/node/index.mjs:540–583,668–686 also accepts batches of Live Interaction events.
A WebSocket message can carry one event or a nonempty events array.
A batch is indivisible. The first and last real output must occur in separate WebSocket messages to prove early delivery.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| gem.live.batch | ws | [Google SDK][sdk] | Preserve batched client and server events as one message each. Keep named audio tracks distinct. |
| agy.private | json+sse | [CLI descriptor](clients.md) | Keep internal cache and tool retrieval fields, candidate finish variants, granular usage and content annotations distinct from the public schema. |

[gen]: https://aistudio.google.com/api-reference/generate-content
[sdk]: https://unpkg.com/@google/genai@3.11.1/dist/node/index.mjs
