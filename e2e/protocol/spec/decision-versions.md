# TypeSafe model aliases and compression

Use the [model table][models] for the December 18 snapshot.
Use [RFC 8878][zstd] for the window descriptor and raw block.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.jev.aliases | json | [TypeSafe models][models] | Keep the request alias and actual response model distinct. Exercise the context opt-in independently of image support. |

[models]: https://docs.typesafe.ai/models
[zstd]: https://www.rfc-editor.org/rfc/rfc8878.html#section-3.1.1.1.2
