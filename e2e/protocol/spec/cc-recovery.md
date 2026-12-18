# Claude Code fallback and recovery

Use the [Claude Code 2.1.316 macOS arm64 package][cc] identified in [clients.md](clients.md).
The module numbers below refer to the same executable.
The test client supplies these settings. The gateway must preserve each request independently.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| cc.fallback | json | [Modules 103, 243, 512][cc] | Preserve an explicit false stream flag, a 300-second SDK timeout and the 64000-token fallback ceiling. Keep a smaller limit. Cap an enabled budget below that limit. Adaptive mode has no budget. |
| cc.resumption | sse | [Modules 149 and 512][cc] | Keep the thinking-resumption beta. Preserve boolean resumable in the event or in its delta after truncation. Keep both values even when they differ. |
| cc.count.client | json | [Module 512][cc] | Preserve the reduced token count request and its beta subset. Send thinking only for signed or redacted history. Use adaptive or a manual budget of 1024. |

The `rSr` fallback uses `YSr` with `XMn`. The SDK sends timeout values in seconds.
The `s_n` parser reads `delta` before the enclosing event.
The `v6e` counter uses `u1t` to inspect assistant messages. The `kGe` helper selects the thinking branch.
These examples do not require the gateway to generate retries or resolve conflicting fields.

[cc]: https://registry.npmjs.org/@anthropic-ai/claude-code-darwin-arm64/2.1.316
