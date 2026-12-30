const token = (scope: string[], color: string, fontStyle?: string) => ({
  scope,
  settings: { foreground: `hsl(var(--${color}))`, fontStyle },
});

/** The colors that the console uses for JSON. They are variables, so one theme serves light and dark. */
export const codeTheme = {
  name: "monoize",
  type: "light" as const,
  colors: {
    "editor.background": "transparent",
    "editor.foreground": "hsl(var(--foreground))",
  },
  settings: [
    { settings: { foreground: "hsl(var(--foreground))" } },
    token(
      ["comment", "punctuation.definition.comment"],
      "muted-foreground",
      "italic",
    ),
    token(["string", "constant.other.symbol", "markup.inserted"], "success"),
    token(
      [
        "constant.numeric",
        "constant.language",
        "constant.character",
        "variable.other.constant",
      ],
      "warning",
    ),
    token(
      [
        "keyword",
        "storage",
        "keyword.operator.new",
        "entity.name.tag",
        "markup.heading",
      ],
      "primary",
    ),
    token(
      [
        "entity.name.function",
        "support.function",
        "entity.name.type",
        "support.type",
        "entity.other.attribute-name",
        "support.type.property-name",
      ],
      "info",
    ),
    token(["invalid", "markup.deleted"], "error-foreground"),
    token(["keyword.operator", "punctuation"], "muted-foreground"),
  ],
};
