# Google embedding job clients

Read the published [@google/genai 3.11.1 module][node].
See createEmbeddingsBatchJobParametersToMldev, embeddingsBatchJobSourceToMldev, embedContentBatchToMldev and batchJobFromMldev.
The [REST reference][rest] defines the type of each line of a result file.

| Capability | Transport | Source | Required behavior |
| --- | --- | --- | --- |
| emb.job.sdk | json | [Google SDK][node] · [REST][rest] | Keep the model in the path. Preserve file_name, inline request fields, and metadata.output. Distinguish file rows from inline response wrappers. |

[node]: https://unpkg.com/@google/genai@3.11.1/dist/node/index.mjs
[rest]: https://aistudio.google.com/api-reference/embeddings/async-batch-embed-content?api-version=v1
