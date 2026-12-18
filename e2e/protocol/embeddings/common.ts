import { json, request, type Obj, type Reply, type Target } from "../contract";
import { route, same, single } from "../examples";

export const small = "text-embedding-3-small";
export const large = "text-embedding-3-large";
export const ada = "text-embedding-ada-002";
export const old = "gemini-embedding-001";
export const current = "gemini-embedding-2";
export const path = "/v1/embeddings";
export const word = "North pier.";
export const phrase = "Ferry leaves at 09:35.";
export const multilingual = "北岸🚢\r\nCafé e\u0301 \t";
export const document = [word, multilingual, phrase, word];
export const identity = (model: string, extra: Partial<Target> = {}) =>
  route("chat_completion", model, extra);
export const prefix = (id: string) => "embedding/" + id;
export const stats = (tokens: number) => ({
  prompt_tokens: tokens,
  total_tokens: tokens,
});

/** Sparse synthetic vectors. Retain edge positions and enough variation to detect sorting and truncation. */
export function vector(dimensions: number, index = 0) {
  const values = Array<number>(dimensions).fill(0);
  const sign = index % 2 === 0 ? 1 : -1;
  if (dimensions === 1) return [sign];
  if (dimensions <= 3) {
    values[0] = sign * 0.6;
    values[dimensions - 1] = -sign * 0.8;
  } else {
    values[0] = 0.5 * sign;
    values[1 + (index % (dimensions - 3))] = -0.5;
    values[dimensions - 2] = 0.5;
    values[dimensions - 1] = -0.5 * sign;
  }
  return values;
}

/** Encode the explicitly authored components in IEEE-754 binary32 order, without a model or an SDK. */
export function base64(values: number[]) {
  const raw = Buffer.alloc(values.length * 4);
  values.forEach((value, index) => raw.writeFloatLE(value, 4 * index));
  return raw.toString("base64");
}

export function rows(values: (number[] | string)[], documents?: number[]) {
  return values.map((embedding, index) => ({
    object: "embedding",
    index,
    embedding,
    ...(documents ? { document_index: documents[index] } : {}),
  }));
}
export const list = (
  model: string,
  vectors: (number[] | string)[],
  tokens: number,
  extra: Obj = {},
) => ({
  object: "list",
  model,
  data: rows(vectors),
  usage: stats(tokens),
  ...extra,
});
export const input = (model: string, input: unknown, extra: Obj = {}) => ({
  model,
  input,
  ...extra,
});
export function native(
  id: string,
  tag: string,
  body: Obj,
  reply: Reply,
  note?: string,
  extra: Partial<Target> = {},
) {
  return single(
    prefix(id),
    tag,
    identity(String(body.model), extra),
    same(request(path, body), reply),
    note,
  );
}
export function result(
  id: string,
  tag: string,
  body: Obj,
  vectors: (number[] | string)[],
  tokens: number,
  note?: string,
) {
  return native(
    id,
    tag,
    body,
    json(list(String(body.model), vectors, tokens)),
    note,
  );
}
