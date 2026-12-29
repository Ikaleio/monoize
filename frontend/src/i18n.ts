import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import * as features from "@/features";
import { preferredLanguage } from "@/lib/shell";
import en from "./locales/en.json";
import zh from "./locales/zh.json";
import ja from "./locales/ja.json";
import zhTW from "./locales/zh-TW.json";
import desktopEn from "./locales/desktop/en.json";
import desktopZh from "./locales/desktop/zh.json";
import desktopJa from "./locales/desktop/ja.json";
import desktopZhTW from "./locales/desktop/zh-TW.json";

export type SupportedLanguage = "en" | "zh" | "ja" | "zh-TW";

const LANGUAGE_KEY = "urp_language";
export const SUPPORTED_LANGUAGES: SupportedLanguage[] = [
  "en",
  "zh",
  "zh-TW",
  "ja",
];

function getInitialLanguage(): SupportedLanguage {
  if (features.shell) return preferredLanguage();
  const saved = localStorage.getItem(LANGUAGE_KEY);
  if (saved && SUPPORTED_LANGUAGES.includes(saved as SupportedLanguage)) {
    return saved as SupportedLanguage;
  }

  const browserLang = navigator.language;
  // zh-TW, zh-HK → zh-TW; zh, zh-CN → zh
  if (browserLang.startsWith("zh")) {
    return browserLang === "zh-TW" || browserLang === "zh-HK" ? "zh-TW" : "zh";
  }
  if (browserLang.startsWith("ja")) {
    return "ja";
  }
  return "en";
}

const initialLanguage = getInitialLanguage();
// Set before the first render so assistive technology and font selection see the right language.
document.documentElement.lang = initialLanguage;

i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
    zh: { translation: zh },
    ja: { translation: ja },
    "zh-TW": { translation: zhTW },
  },
  lng: initialLanguage,
  fallbackLng: "en",
  interpolation: {
    escapeValue: false,
  },
});

if (features.shell) {
  const texts = {
    en: desktopEn,
    zh: desktopZh,
    ja: desktopJa,
    "zh-TW": desktopZhTW,
  };
  for (const [language, part] of Object.entries(texts)) {
    i18n.addResourceBundle(language, "translation", part, true);
  }
}

i18n.on("languageChanged", (lng) => {
  localStorage.setItem(LANGUAGE_KEY, lng);
  document.documentElement.lang = lng;
});

export default i18n;

export function setLanguage(lang: SupportedLanguage) {
  i18n.changeLanguage(lang);
}

export function getCurrentLanguage(): SupportedLanguage {
  return i18n.language as SupportedLanguage;
}
