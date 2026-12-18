import { json, type Obj } from "../contract";
import type { Plan } from "../examples";
import { openaiError } from "../fixtures/errors";
import {
  ada,
  base64,
  document,
  input,
  large,
  list,
  multilingual,
  native,
  phrase,
  result,
  rows,
  small,
  vector,
  word,
} from "./common";

const text = "emb.openai.text";
const token = "emb.openai.tokens";
const output = "emb.openai.vector";
const bytes = "emb.openai.base64";
const edge = "emb.openai.limits";
const lexical = "emb.tokenizer " + edge;
const tokens = [0, 931, 42, 931];
const ragged = [[0, 931, 42, 931], [0], [42, 42], [0, 931, 42, 931]];
const user = "account-ferry-7";
const reject = (
  name: string,
  q: Obj,
  param: string,
  message: string,
  cap = edge,
) =>
  native(
    "openai/reject-" + name,
    cap,
    q,
    openaiError("json", message, param, "invalid_value"),
  );
const batch = (size: number, indices = [0, 1, 2, 0]) =>
  indices.map((i) => vector(size, i));

function* basic(): Plan {
  for (const [model, length] of [
    [small, 1536],
    [large, 3072],
    [ada, 1536],
  ] as const) {
    const root = "openai/" + model + "/";
    const dimension = length === 1536 ? 768 : 1024;
    // Sources checked 2026-12-18 · emb.openai.text emb.openai.vector
    // https://developers.openai.com/api/reference/resources/embeddings/methods/create
    yield result(
      root + "scalar",
      text + " " + output,
      input(model, word),
      [vector(length)],
      3,
    );
    // Sources checked 2026-12-18 · emb.openai.text
    // https://developers.openai.com/api/reference/resources/embeddings/methods/create
    yield result(
      root + "one",
      text,
      input(model, [multilingual], { encoding_format: "float", user }),
      [vector(length)],
      13,
    );
    // Sources checked 2026-12-18 · emb.openai.text emb.openai.vector
    // https://developers.openai.com/api/reference/resources/embeddings/methods/create
    yield result(
      root + "batch",
      text + " " + output,
      input(model, document),
      batch(length),
      28,
    );
    // Sources checked 2026-12-18 · emb.openai.tokens
    // https://developers.openai.com/api/reference/resources/embeddings/methods/create
    yield result(
      root + "tokens",
      token,
      input(model, tokens),
      [vector(length)],
      tokens.length,
    );
    // Sources checked 2026-12-18 · emb.openai.tokens
    // https://developers.openai.com/api/reference/resources/embeddings/methods/create
    yield result(
      root + "token-batch",
      token,
      input(model, ragged, { encoding_format: "float" }),
      batch(length),
      11,
    );
    // Sources checked 2026-12-18 · emb.openai.tokens
    // https://developers.openai.com/api/reference/resources/embeddings/methods/create
    yield result(
      root + "zero-token",
      token,
      input(model, [0]),
      [vector(length)],
      1,
    );
    // Sources checked 2026-12-18 · emb.openai.tokens
    // https://developers.openai.com/api/reference/resources/embeddings/methods/create
    yield result(
      root + "one-token-list",
      token,
      input(model, [[0]]),
      [vector(length)],
      1,
    );
    // Sources checked 2026-12-18 · emb.openai.base64
    // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
    yield result(
      root + "binary-default-length",
      bytes,
      input(model, phrase, { encoding_format: "base64" }),
      [base64(vector(length))],
      9,
      "This matches the optimized SDK wire encoding. The application may decode it after delivery.",
    );
    if (model === ada) {
      // Sources checked 2026-12-18 · emb.openai.limits
      // https://developers.openai.com/api/reference/resources/embeddings/methods/create
      yield reject(
        "ada-dimension",
        input(model, word, { dimensions: length }),
        "dimensions",
        "This model has fixed dimensions.",
      );
      continue;
    }
    for (const dimensions of [1, 2, 3, 128, dimension, length - 1, length]) {
      for (const encoding_format of ["float", "base64"]) {
        const q = input(model, document, { dimensions, encoding_format, user });
        const expected = batch(dimensions);
        // Sources checked 2026-12-18 · emb.openai.vector emb.openai.base64
        // https://developers.openai.com/api/reference/resources/embeddings/methods/create
        // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
        yield result(
          root + encoding_format + "-" + dimensions,
          encoding_format === "float" ? output : bytes,
          q,
          encoding_format === "float" ? expected : expected.map(base64),
          28,
        );
      }
    }
    yield* basicDimension(model, length, root);
  }
  yield* basicProviderIndex();
}

function* basicDimension(
  model: "text-embedding-3-small" | "text-embedding-3-large",
  length: 1536 | 3072,
  root: string,
): Plan {
  for (const dimensions of [-1, 0, 1.25, length + 1])
    // Sources checked 2026-12-18 · emb.openai.limits
    // https://developers.openai.com/api/reference/resources/embeddings/methods/create
    yield reject(
      model + "-dimension-" + dimensions,
      input(model, word, { dimensions }),
      "dimensions",
      "Dimensions are outside the model's supported range.",
    );
  // Sources checked 2026-12-18 · emb.openai.vector
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield result(
    root + "mixed-precision",
    output,
    input(model, multilingual, { dimensions: 6, encoding_format: "float" }),
    [
      [
        0.6000000238418579,
        -0.800000011920929,
        0,
        2 ** -70,
        -(2 ** -100),
        2 ** -126,
      ],
    ],
    13,
  );
}

function* basicProviderIndex(): Plan {
  const dimensions = 6;
  const values = batch(dimensions);
  const q = input(small, document, { encoding_format: "float", dimensions });
  const ordered = rows(values);
  // Sources checked 2026-12-18 · emb.openai.vector
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield native(
    "openai/provider-index",
    output,
    q,
    json(
      list(small, values, 28, {
        data: [ordered[2], ordered[0], ordered[3], ordered[1]],
      }),
    ),
    "Synthetic reordered provider batch. A native proxy must preserve both the wire order and the explicit indices.",
  );
  const exact = [0, -0, 0.5, -0.5, 0.5, -0.5, 2 ** -149, -(2 ** -126)];
  // Sources checked 2026-12-18 · emb.openai.base64
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
  yield result(
    "openai/binary-sign-bits",
    bytes,
    input(small, [tokens, [42]], {
      dimensions: exact.length,
      encoding_format: "base64",
    }),
    [base64(exact), base64([...exact].reverse())],
    5,
    "A decimal round trip can discard signed zero or subnormal bits.",
  );
  // Sources checked 2026-12-18 · emb.openai.base64
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
  yield result(
    "openai/binary-literal",
    bytes,
    input(small, "000", { dimensions: 1, encoding_format: "base64" }),
    ["AACAPw=="],
    1,
  );
  // Sources checked 2026-12-18 · emb.openai.base64
  // https://github.com/openai/openai-node/blob/v7.77.0/src/resources/embeddings.ts
  yield result(
    "openai/binary-one",
    bytes,
    input(small, ["000", "001"], { dimensions: 1, encoding_format: "base64" }),
    ["AACAPw==", "AACAvw=="],
    2,
  );
  const errors: Record<string, unknown> = {
    empty: "",
    emptyBatch: [],
    emptyRow: [[]],
    blankElement: [word, ""],
    nested: [[[0]]],
    mixed: ["000", 931],
    mixedRows: ["North", [931]],
    invalidItem: [true],
    invalidNumber: [0.5],
    negative: [-1],
    unknown: [50000000],
    null: null,
    object: { text: word },
  };
  for (const [key, value] of Object.entries(errors))
    // Sources checked 2026-12-18 · emb.openai.limits
    // https://developers.openai.com/api/reference/resources/embeddings/methods/create
    yield reject(
      key,
      input(small, value),
      "input",
      "Expected nonempty text or valid token IDs.",
    );
  // Sources checked 2026-12-18 · emb.openai.limits
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield reject(
    "format",
    input(small, word, { encoding_format: "hex" }),
    "encoding_format",
    "Expected float or base64.",
  );
  // Sources checked 2026-12-18 · emb.openai.limits
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield reject("missing", { model: small }, "input", "Input is required.");
  // Sources checked 2026-12-18 · emb.openai.limits
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield native(
    "openai/quota",
    edge,
    input(small, [phrase]),
    openaiError(
      "json",
      "Too many embedding requests.",
      null,
      "rate_limit_exceeded",
      429,
      "rate_limit_error",
      {
        "retry-after": "2",
        "x-request-id": "req_embed_42",
      },
    ),
  );
}

function* limits(): Plan {
  const q = (data: unknown) => input(small, data, { dimensions: 2 });
  const full = Array<string>(2048).fill("000");
  // Sources checked 2026-12-18 · emb.openai.limits
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield result(
    "openai/2048-text",
    edge,
    q(full),
    Array.from({ length: 2048 }, () => vector(2)),
    2048,
  );
  // Sources checked 2026-12-18 · emb.openai.limits
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield reject(
    "2049-text",
    q([...full, "000"]),
    "input",
    "At most 2048 inputs.",
  );
  const ids = Array<number>(2048).fill(931);
  // Sources checked 2026-12-18 · emb.openai.limits emb.openai.tokens
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield result(
    "openai/2048-tokens",
    edge + " " + token,
    q(ids),
    [vector(2)],
    2048,
  );
  // Sources checked 2026-12-18 · emb.openai.limits
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield reject(
    "2049-tokens",
    q([...ids, 931]),
    "input",
    "At most 2048 top-level integers.",
  );
  // Sources checked 2026-12-18 · emb.openai.limits
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield result(
    "openai/2048-lists",
    edge,
    q(ids.map((v) => [v])),
    ids.map(() => vector(2)),
    2048,
  );
  // Sources checked 2026-12-18 · emb.openai.limits
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield reject(
    "2049-lists",
    q([...ids, 931].map((v) => [v])),
    "input",
    "At most 2048 sequences.",
  );
  yield* limitsOpenaiLength(q, ids);
}

function* limitsOpenaiLength(
  q: (data: unknown) => { model: string; input: unknown },
  ids: number[],
): Plan {
  const digits = (length: number) => "000".repeat(length);
  for (const n of [8191, 8192])
    // Sources checked 2026-12-18 · emb.tokenizer emb.openai.limits
    // https://developers.openai.com/api/docs/guides/embeddings
    // https://github.com/openai/tiktoken/blob/main/tiktoken_ext/openai_public.py#L75-L92
    // https://developers.openai.com/api/reference/resources/embeddings/methods/create
    yield result("openai/length-" + n, lexical, q(digits(n)), [vector(2)], n);
  // Sources checked 2026-12-18 · emb.tokenizer emb.openai.limits
  // https://developers.openai.com/api/docs/guides/embeddings
  // https://github.com/openai/tiktoken/blob/main/tiktoken_ext/openai_public.py#L75-L92
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield reject(
    "8193",
    q(digits(8193)),
    "input",
    "One input exceeds the token limit.",
    lexical,
  );
  // Sources checked 2026-12-18 · emb.tokenizer emb.openai.limits
  // https://developers.openai.com/api/docs/guides/embeddings
  // https://github.com/openai/tiktoken/blob/main/tiktoken_ext/openai_public.py#L75-L92
  // https://developers.openai.com/api/reference/resources/embeddings/methods/create
  yield reject(
    "oversized-row",
    q([digits(1), digits(8193)]),
    "input[1]",
    "Second input is too long.",
    lexical,
  );
  for (const total of [299999, 300000, 300001]) {
    const rest = total - 36 * 8192;
    const rows = [...Array<string>(36).fill(digits(8192)), digits(rest)];
    if (total > 300000)
      // Sources checked 2026-12-18 · emb.tokenizer emb.openai.limits
      // https://developers.openai.com/api/docs/guides/embeddings
      // https://github.com/openai/tiktoken/blob/main/tiktoken_ext/openai_public.py#L75-L92
      // https://developers.openai.com/api/reference/resources/embeddings/methods/create
      yield reject(
        "aggregate-" + total,
        q(rows),
        "input",
        "Combined input exceeds 300000 tokens.",
        lexical,
      );
    else
      // Sources checked 2026-12-18 · emb.tokenizer emb.openai.limits
      // https://developers.openai.com/api/docs/guides/embeddings
      // https://github.com/openai/tiktoken/blob/main/tiktoken_ext/openai_public.py#L75-L92
      // https://developers.openai.com/api/reference/resources/embeddings/methods/create
      yield result(
        "openai/aggregate-" + total,
        lexical,
        q(rows),
        [...Array(36).fill(vector(2)), vector(2, 1)],
        total,
      );
    const tail = total - 146 * 2048;
    const lists = [...Array<number[]>(146).fill(ids), ids.slice(0, tail)];
    if (total > 300000)
      // Sources checked 2026-12-18 · emb.openai.limits
      // https://developers.openai.com/api/reference/resources/embeddings/methods/create
      yield reject(
        "aggregate-lists-" + total,
        edgeInput(lists),
        "input",
        "Combined input is too long.",
      );
    else
      // Sources checked 2026-12-18 · emb.openai.limits
      // https://developers.openai.com/api/reference/resources/embeddings/methods/create
      yield result(
        "openai/aggregate-lists-" + total,
        edge,
        edgeInput(lists),
        [...Array(146).fill(vector(2)), vector(2, 1)],
        total,
      );
  }
}
const edgeInput = (ids: number[][]) => input(large, ids, { dimensions: 2 });

export function* openAIEmbeddings(): Plan {
  yield* basic();
  yield* limits();
}
