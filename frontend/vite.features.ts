import type { Plugin } from "vite";

/**
 * Writes the value of each `features.x` into the code. The bundler would inline it by itself, but
 * only after it has followed every `import()`, so the pages of features that are off would be built.
 */
export function inlineFeatures(features: Record<string, unknown>): Plugin {
  return {
    name: "inline-features",
    apply: "build",
    enforce: "pre",
    transform: {
      filter: { code: /from ["']@\/features["']/ },
      handler: (code) => ({
        code: code.replace(/\bfeatures\.(\w+)/g, (reference, name) =>
          typeof features[name] === "boolean"
            ? String(features[name])
            : reference,
        ),
        map: null,
      }),
    },
  };
}
