# Decision confidence

The numeric scale is provider-specific. Preserve the reported confidence during conversion when the destination can carry it.
Do not recalculate another model's confidence from a transferred probability map.
For one-option shapes the published Jev formulas divide by zero. The single-option fixture supplies a synthetic provider result.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.jev.concentration | json | [TypeSafe][ts] | Exercise normalized choice concentration and score spread around the mode. Include the zero floor and two orders of the same mass. |
| dec.clef.concentration | json | [Ollama][ol] | Preserve normalized entropy confidence, four-decimal rounding and ties. Do not apply another model's formula. |

[ts]: https://docs.typesafe.ai/confidence#how-confidence-is-calculated
[ol]: https://docs.ollama.com/api/systemone
