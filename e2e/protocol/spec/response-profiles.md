# Responses guide and release profiles

Checked on 2026-12-18. These guide controls can extend the generated API schemas.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| resp.web.filters | json+sse+ws | [Domain filtering][web] | Carry both allowed_domains and blocked_domains. Exercise individual entries and the 100-domain limit in each direction. |
| resp.fast.returned | json+sse+ws | [Fast][fast] · [Create][create] · [Compact][compact] | Preserve the effective value supplied by the server, including fast, priority and a downgrade. Do not infer the output from the requested value. |

The web guide specifies blocked domains even when an SDK exposes only allowed domains.
The Fast guide describes priority returns for GPT-5.6 and earlier.
The create reference describes priority generally. The compact reference also describes dedicated fast capacity.
The examples pin each simulated provider response, including the effective tier, independently.

Use [retirement dates][deprecations] to interpret older shapes.
OpenAI retired GPT-5 on 2026-12-11 and o4-mini on 2026-10-23.
Their successful exchanges in this suite describe historical API behavior.

[web]: https://developers.openai.com/api/docs/guides/tools-web-search
[fast]: https://developers.openai.com/api/docs/guides/fast-mode
[create]: https://developers.openai.com/api/reference/resources/responses/methods/create
[compact]: https://developers.openai.com/api/reference/resources/responses/methods/compact
[deprecations]: https://developers.openai.com/api/docs/deprecations
