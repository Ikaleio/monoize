# Model and framing constraints

These source notes refine the version choices for the inventory. They do not change the original matrix.

* [Google deprecations](https://aistudio.google.com/docs/deprecations#gemini-2.5-flash-models) identifies an automatic model switch for gemini-2.5-flash on 2026-12-01.
  Use gemini-2.5-flash-lite for the eligible 2.5 profile. That endpoint requires prior access.
* [OpenAI function calling](https://developers.openai.com/api/docs/guides/function-calling#tool-choice) distinguishes one forced function from one or more required functions.
  [Google FunctionCall](https://aistudio.google.com/api-reference/generate-content#FunctionCall) has an object argument.
  A single atomic object without any other content provides no evidence of early piecewise delivery.
* [Anthropic streaming](https://platform.claude.com/docs/en/build-with-claude/streaming) uses cumulative message usage.
  [Chat chunk usage](https://developers.openai.com/api/reference/resources/chat/subresources/completions/streaming-events) can arrive only at the end.
  A translation cannot know final token counts during the first upstream delta.
* [OpenAI events](https://developers.openai.com/api/reference/resources/responses/streaming-events) omit a normal summary part status.
  [WS errors](https://developers.openai.com/api/reference/resources/responses/websocket-events) put response headers inside the error.
* [Anthropic errors](https://platform.claude.com/docs/en/api/errors#error-codes) identify the spend limit in error.details.error_code.
  [Google RPC](https://cloud.google.com/apis/design/errors) defines typed error details. Retain machine-readable distinctions when translating errors.

Checked 2026-12-18. The access condition describes the provider profile. The fixtures use no provider credentials.
