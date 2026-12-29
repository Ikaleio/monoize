import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { Plugin } from "vite";

type Texts = { [key: string]: string | Texts };

const LOCALE_FILE = /[\\/]src[\\/]locales[\\/](?:desktop[\\/])?[\w-]+\.json$/;
const PLACEHOLDER = /(["'`])@texts:([\w/-]+)@\1/g;
/** A string or the start of a template that reads like the path of a text. */
const KEY = /(["'`])([A-Za-z]\w*(?:\.[\w-]+)*\.?)(?:\1|\$\{)/g;
/** The section that all keys of one `useTranslation` start with. */
const PREFIX = /\bkeyPrefix:\s*(["'`])([\w.]+)\1/g;
/** A line of source whose strings are texts. Elsewhere a string can look like a key and be something else. */
const TEXT_LINE = /\bt\(|Key\b/;
const BUILT_KEY = /\bt\(\s*`\$\{/;
/** What i18next appends to a key by itself. */
const PLURAL = /_(?:zero|one|two|few|many|other)$/;

const root = resolve(import.meta.dirname, "src");
const readTexts = (name: string): Texts =>
  JSON.parse(readFileSync(resolve(root, "locales", `${name}.json`), "utf8"));

function* entries(texts: Texts, path = ""): Generator<[string, string]> {
  for (const [key, value] of Object.entries(texts)) {
    if (typeof value === "string") yield [path + key, value];
    else yield* entries(value, `${path}${key}.`);
  }
}

/** The texts that code refers to: by their whole key, or by the start of a key that is completed at run time. */
function findKeys(code: string, texts: Texts) {
  const exact = new Set<string>();
  const starts = new Set<string>();
  for (const [match, , key] of code.matchAll(KEY)) {
    if (!key.includes(".") || !Object.hasOwn(texts, key.split(".", 1)[0]))
      continue;
    if (match.endsWith("${") || key.endsWith(".")) starts.add(key);
    else exact.add(key);
  }
  for (const [, , section] of code.matchAll(PREFIX)) starts.add(`${section}.`);
  return { exact, starts };
}

function keep(
  texts: Texts,
  isUsed: (key: string) => boolean,
  path = "",
): Texts {
  const result: Texts = {};
  for (const [key, value] of Object.entries(texts)) {
    if (typeof value === "string") {
      if (isUsed(path + key)) result[key] = value;
      continue;
    }
    const inner = keep(value, isUsed, `${path}${key}.`);
    if (Object.keys(inner).length) result[key] = inner;
  }
  return result;
}

/**
 * Puts only the texts into the build that its code refers to, and fails when one of them is missing.
 * The code of features that are off is gone by the time the bundle is written, so its texts go too.
 */
export function trimTexts(languages: readonly string[]): Plugin {
  const all: Texts = { ...readTexts("en") };
  for (const [section, value] of Object.entries(readTexts("desktop/en"))) {
    all[section] = { ...(all[section] as Texts), ...(value as Texts) };
  }
  const texts = new Set<string>();
  return {
    name: "trim-texts",
    apply: "build",
    enforce: "pre",
    load: {
      filter: { id: LOCALE_FILE },
      handler(id) {
        const name = id
          .replaceAll("\\", "/")
          .split("/src/locales/")[1]
          .slice(0, -".json".length);
        return JSON.stringify(`@texts:${name}@`);
      },
    },
    transform: {
      filter: { id: /[\\/]src[\\/].*\.tsx?$/ },
      handler(code, id) {
        if (BUILT_KEY.test(code))
          this.error(
            `${id} builds the start of a text's key, so its texts cannot be found.`,
          );
        for (const line of code.split("\n")) {
          if (TEXT_LINE.test(line))
            for (const key of findKeys(line, all).exact) texts.add(key);
        }
      },
    },
    generateBundle: {
      order: "post",
      handler(_, bundle) {
        const chunks = Object.values(bundle).filter(
          (output) => output.type === "chunk",
        );
        const { exact, starts } = findKeys(
          chunks.map((chunk) => chunk.code).join("\n"),
          all,
        );
        const isUsed = (key: string) => {
          if (exact.has(key) || exact.has(key.replace(PLURAL, ""))) return true;
          for (const start of starts) if (key.startsWith(start)) return true;
          // A key can also name a whole section.
          for (
            let dot = key.lastIndexOf(".");
            dot > 0;
            dot = key.lastIndexOf(".", dot - 1)
          ) {
            if (exact.has(key.slice(0, dot))) return true;
          }
          return false;
        };

        const shown = new Set<string>();
        for (const language of languages) {
          const known = new Set<string>();
          for (const name of [language, `desktop/${language}`]) {
            for (const [key, text] of entries(readTexts(name))) {
              known.add(key).add(key.replace(PLURAL, ""));
              for (
                let dot = key.indexOf(".");
                dot > 0;
                dot = key.indexOf(".", dot + 1)
              )
                known.add(key.slice(0, dot));
              if (isUsed(key))
                for (const character of text) shown.add(character);
            }
          }
          const missing = [...exact].filter(
            (key) => texts.has(key) && !known.has(key),
          );
          if (missing.length)
            this.error(`Texts missing in ${language}: ${missing.join(", ")}`);
        }

        const covered = readFileSync(
          resolve(root, "features/fonts/characters.txt"),
          "utf8",
        );
        const uncovered = [...shown].filter(
          (character) => character > "\u2e7f" && !covered.includes(character),
        );
        if (uncovered.length) {
          this.warn(
            `The embedded fonts lack ${uncovered.join("")}. Run: uv run scripts/desktop-fonts.py`,
          );
        }

        for (const chunk of chunks) {
          chunk.code = chunk.code.replace(
            PLACEHOLDER,
            (_match, _quote, name: string) => {
              const kept = keep(readTexts(name), isUsed);
              return `JSON.parse(${JSON.stringify(JSON.stringify(kept))})`;
            },
          );
        }
      },
    },
  };
}
