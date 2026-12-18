# Structured decision input limits

The [TypeSafe image guide][image] and [transport reference][body] apply limits at different stages.
The mock can report the result of server-side processing. A gateway cannot infer the exact re-encoded byte count.
Count bytes on the wire, decoded file bytes and reference expansion separately.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| dec.jev.references | json | [Image references][image] | Keep exact and substring matches, repeated values and non-replaced keys. Apply 1,024 bytes per reference and 65,536 bytes overall. Separate small or damaged images from excessive dimensions and post-processing limits. |
| dec.jev.compression | json | [Transport][body] | Check compressed and decompressed size independently, a single encoding, the zstd window limit, invalid numbers and field nesting. |
| dec.jev.versions | json | [Images][image] | Separate image support in Jev 1.13 from box support in 1.14 and later. |

[image]: https://docs.typesafe.ai/images
[body]: https://docs.typesafe.ai/api/errors
