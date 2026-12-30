import type { CodeHighlighterPlugin } from "streamdown/core";
import { createHighlighterCore } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";
import { codeTheme } from "./code-theme";

/**
 * The server carries every file of the console, and all languages of Shiki would add 12 MB to it.
 * Code in another language stays plain.
 */
const LANGUAGES = {
  bash: () => import("shiki/langs/bash.mjs"),
  c: () => import("shiki/langs/c.mjs"),
  csharp: () => import("shiki/langs/csharp.mjs"),
  css: () => import("shiki/langs/css.mjs"),
  diff: () => import("shiki/langs/diff.mjs"),
  docker: () => import("shiki/langs/docker.mjs"),
  go: () => import("shiki/langs/go.mjs"),
  html: () => import("shiki/langs/html.mjs"),
  ini: () => import("shiki/langs/ini.mjs"),
  java: () => import("shiki/langs/java.mjs"),
  json: () => import("shiki/langs/json.mjs"),
  kotlin: () => import("shiki/langs/kotlin.mjs"),
  lua: () => import("shiki/langs/lua.mjs"),
  php: () => import("shiki/langs/php.mjs"),
  powershell: () => import("shiki/langs/powershell.mjs"),
  python: () => import("shiki/langs/python.mjs"),
  rust: () => import("shiki/langs/rust.mjs"),
  sql: () => import("shiki/langs/sql.mjs"),
  swift: () => import("shiki/langs/swift.mjs"),
  toml: () => import("shiki/langs/toml.mjs"),
  tsx: () => import("shiki/langs/tsx.mjs"),
  xml: () => import("shiki/langs/xml.mjs"),
  yaml: () => import("shiki/langs/yaml.mjs"),
};
type Language = keyof typeof LANGUAGES;

const ALIASES: Record<string, Language> = {
  "c#": "csharp",
  cs: "csharp",
  cpp: "c",
  "c++": "c",
  dockerfile: "docker",
  golang: "go",
  h: "c",
  javascript: "tsx",
  js: "tsx",
  jsonc: "json",
  jsx: "tsx",
  kt: "kotlin",
  mjs: "tsx",
  patch: "diff",
  ps1: "powershell",
  py: "python",
  rs: "rust",
  sh: "bash",
  shell: "bash",
  svg: "xml",
  ts: "tsx",
  typescript: "tsx",
  yml: "yaml",
  zsh: "bash",
};

const languageOf = (name: string): Language | undefined => {
  const key = name.trim().toLowerCase();
  return Object.hasOwn(LANGUAGES, key) ? (key as Language) : ALIASES[key];
};

/** Longer code blocks the page for too long. */
const MAX_CHARS = 100_000;

export async function createHighlighter(): Promise<CodeHighlighterPlugin> {
  const shiki = await createHighlighterCore({
    themes: [codeTheme],
    langs: [],
    engine: createJavaScriptRegexEngine({ forgiving: true }),
  });
  const colored = (code: string, lang: Language) =>
    shiki.codeToTokens(code, { lang, theme: codeTheme.name });
  return {
    name: "shiki",
    type: "code-highlighter",
    getThemes: () => [codeTheme, codeTheme],
    getSupportedLanguages: () => Object.keys(LANGUAGES),
    supportsLanguage: (name) => languageOf(name) !== undefined,
    highlight({ code, language }, callback) {
      const lang = languageOf(language);
      if (!lang || code.length > MAX_CHARS) return null;
      if (shiki.getLoadedLanguages().includes(lang)) return colored(code, lang);
      void shiki
        .loadLanguage(LANGUAGES[lang]())
        .then(() => callback?.(colored(code, lang)));
      return null;
    },
  };
}
