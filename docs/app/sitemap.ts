import type { MetadataRoute } from "next";
import { homeLanguageUrls, sourceLanguage } from "@/lib/i18n";
import { siteUrl } from "@/lib/shared";
import { getLanguageUrls, source } from "@/lib/source";

export const dynamic = "force-static";

/** Lists only the language versions that exist, so untranslated pages stay out of the index. */
export default function sitemap(): MetadataRoute.Sitemap {
  const pages = [
    homeLanguageUrls,
    ...source
      .getPages(sourceLanguage)
      .map((page) => getLanguageUrls(page.slugs)),
  ];

  return pages.flatMap((urls) => {
    const languages = Object.fromEntries(
      Object.entries(urls).map(([lang, url]) => [lang, siteUrl + url]),
    );
    return Object.values(languages).map((url) => ({
      url,
      alternates: { languages },
    }));
  });
}
