# Public reasoning summaries

Checked on 2026-12-18 against [OpenAI summaries](https://developers.openai.com/api/docs/guides/reasoning),
[Claude thinking](https://platform.claude.com/docs/en/build-with-claude/thinking),
[Claude events](https://platform.claude.com/docs/en/build-with-claude/streaming)
and [Gemini thoughts](https://aistudio.google.com/docs/thinking?generate-content=true).
This refines `grid.reason` in [interop](interop.md).

Require a public summary separately from the hidden reasoning case on each ordered pair below.
Use JSON on both sides and the Cartesian product of the listed streaming modes on the two sides.
Use the same requirements when both sides select the same API.

| Interface | Public channel | Stream |
| --- | --- | --- |
| Messages | Summarized thinking | SSE |
| Responses | Reasoning summary text | SSE, Standard WS |
| GenerateContent | Thought text part | SSE, array |

The nine JSON and 25 streaming directions must carry the summary before the answer.
Hold the second summary fragment while checking the first downstream reasoning increment.
An answer delta cannot substitute for it.
Check all private payloads as opaque fixture values. No case requires a vendor signing key.
Keep the nonempty synthetic signature and its delta on native signed Messages traffic.
For a public summary with no supplied signature, use an empty Messages signature placeholder.
Do not require a signature event for the empty placeholder. This mapping is a suite choice.
Check Chat dialects with public reasoning extensions separately under `grid.vendorReason`.
The base Chat contract specifies effort but has no public summary field.
