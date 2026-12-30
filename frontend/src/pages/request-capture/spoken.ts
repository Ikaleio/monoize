import type { Json } from "@/lib/request-capture-types";

/** What an object is, from the fields that name it in the known protocols. */
export function jsonHint(value: Json): string {
  if (value === null || typeof value !== "object" || Array.isArray(value))
    return "";
  const fields = value as { [key: string]: Json };
  return ["type", "role", "name"]
    .map((key) => fields[key])
    .filter((item) => typeof item === "string" && item.length <= 64)
    .join(" · ");
}

/** The names between a conversation and its words, in every known protocol. */
const CONVERSATION =
  /^(?:input|messages|contents|content|parts|nodes|kind|text|summary|reasoning|thinking)$/;

/** Tools carry whole files, and instructions are long and rarely change. */
const ASIDE =
  /\btool(?:_|\b)|\bfunction_|_call\b|_output\b|\b(?:system|developer)\b/;

/**
 * Whether a value belongs to what the user and the model said. People come for those words, so
 * everything around them starts open. `false` also holds for all that is inside.
 */
export function isSpoken(
  value: Json,
  name: string | undefined,
  index: boolean | undefined,
  parent: boolean | undefined,
): boolean | undefined {
  if (parent === false || ASIDE.test(jsonHint(value))) return false;
  if (index) return parent;
  if (name === "system") return false;
  return CONVERSATION.test(name ?? "") ? true : undefined;
}

/** A message in the words of the user. Some protocols send tool results in the user's name. */
export function isUserText(value: Json): boolean {
  if (value === null || typeof value !== "object" || Array.isArray(value))
    return false;
  const { role, content, parts } = value as { [key: string]: Json };
  if (role !== "user") return false;
  const inside = content ?? parts;
  return (
    !Array.isArray(inside) ||
    inside.some((part) => !ASIDE.test(jsonHint(part)) && !hasTool(part))
  );
}

/** Gemini names the kind of a part by its only field. */
const hasTool = (part: Json) =>
  part !== null && typeof part === "object" && "functionResponse" in part;
