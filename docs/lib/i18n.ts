import { defineI18n } from "fumadocs-core/i18n";

/** Pages are written in this language first. */
export const sourceLanguage = "zh";

export const i18n = defineI18n({
  defaultLanguage: "en",
  languages: ["en", "zh", "zh-TW", "ja"],
  // Until a page is translated, the other locales show it in the source language with a notice.
  fallbackLanguage: sourceLanguage,
});

export type Locale = (typeof i18n)["languages"][number];

export const locales = i18n.languages;

/** Console recordings and screenshots exist in Simplified Chinese and English. */
export const consoleLocale: Record<Locale, "zh" | "en"> = {
  en: "en",
  zh: "zh",
  "zh-TW": "zh",
  ja: "en",
};

/** The landing page is written in every language. */
export const homeLanguageUrls: Record<Locale, string> = {
  en: "/en",
  zh: "/zh",
  "zh-TW": "/zh-TW",
  ja: "/ja",
};

export const untranslatedNotice: Record<
  Exclude<Locale, typeof sourceLanguage>,
  string
> = {
  en: "This page has not been translated yet. You are reading the Simplified Chinese version.",
  "zh-TW": "本頁尚未翻譯，目前顯示的是簡體中文版。",
  ja: "このページはまだ翻訳されていません。簡体字中国語版を表示しています。",
};
