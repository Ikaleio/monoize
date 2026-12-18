# Additional Google session profiles

The source snapshot is 2026-12-18. Keep the GenerateContent stream, BidiGenerateContent session and Live Interactions events separate.
This inventory covers HTTP and WebSocket inference. WebRTC transport, device capture and token issuance are outside its scope.
Google [retired Live Music][music] on 2026-12-15. Do not infer active endpoints from the remaining Discovery definitions.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| gem.music.buffered | sse+array | [Lyria][music] | Lyria 4 produces one buffered result. Keep the audio signature and zero output tokens. Report this control separately from live delivery. |
| gem.live.transcribe | ws | [Live ASR][asr] | Receive interim and final utterances. Preserve cumulative SMART edits with source text only at setup. Keep a cleared document empty. Finalize on audioStreamEnd. |
| gem.live.translate | ws | [Live translation][trans] | Carry target language, spoken responses and input and output transcription in their original languages. Keep audio and text distinct. |
| gem.live.interaction | ws | [Live Interactions][li] | Create or attach a live interaction. Preserve store=false, raw event types, audio stream IDs, manual detection boundaries, video frames, transcripts, interruption and completion. |
| gem.live.lifecycle | ws | [Live Interactions][li] | Preserve interaction.update, asynchronous tool calls, results, disconnect, cancellation and requires_reconnection. Use the same interaction ID after reconnect. Allow warm audio without a second start. |
| gem.live.duplex | ws | [Duplex][dx] | Continue sending PCM during output and pauses. Preserve duration usage and custom-function updates. Reject restricted updates. Never require an interrupted event in duplex mode. |

[music]: https://aistudio.google.com/docs/music-generation?generate-content=true#limitations
[asr]: https://aistudio.google.com/docs/live-api/live-transcribe
[trans]: https://aistudio.google.com/docs/live-api/live-translate
[li]: https://aistudio.google.com/docs/live-api/live-interactions#wire-events
[dx]: https://aistudio.google.com/docs/live-api/duplex
