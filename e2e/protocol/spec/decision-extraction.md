# Hosted Clairic fields

The [SDK guide][sdk] defines field variants, thresholds, spans, ranges, forecasts and optional distribution metadata.
The [HTTP schema][http] defines request spelling. Per-answer values are the only guaranteed output.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.hosted.clairic | json | [Clairic][sdk] · [HTTP][http] | Cover list element types, 1–64 forecast steps, log and linear scales, quantiles, state text, null thresholds and image-only inputs. Preserve missing optional metadata. |

[sdk]: https://docs.system-one.dev/en/docs/sdk/clairic
[http]: https://system-one.dev/openapi.json
