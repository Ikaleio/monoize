export const moderationModel = "omni-moderation-latest";
const categories = [
  "harassment",
  "harassment/threatening",
  "hate",
  "hate/threatening",
  "illicit",
  "illicit/violent",
  "self-harm",
  "self-harm/intent",
  "self-harm/instructions",
  "sexual",
  "sexual/minors",
  "violence",
  "violence/graphic",
];

export function score(flagged = false) {
  const values = (value: (key: string) => unknown) =>
    Object.fromEntries(categories.map((key) => [key, value(key)]));
  return {
    type: "moderation_result",
    model: moderationModel,
    flagged,
    categories: values((name) => flagged && name === "violence"),
    category_scores: values((name) =>
      flagged && name === "violence" ? 0.92 : 0.000123,
    ),
    category_applied_input_types: values((name) =>
      name === "violence" ? ["text", "image"] : ["text"],
    ),
  };
}

export function scores(...flags: boolean[]) {
  return {
    type: "moderation_results",
    model: moderationModel,
    results: flags.map(score),
  };
}

export const scoreError = {
  type: "error",
  code: "moderation_error",
  message: "Scoring unavailable.",
};

export function moderation(
  input: "score" | "block" = "score",
  output: "score" | "block" = "score",
) {
  return {
    model: moderationModel,
    policy: { input: { mode: input }, output: { mode: output } },
  };
}
