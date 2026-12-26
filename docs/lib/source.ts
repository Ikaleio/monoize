import { flattenTree } from "fumadocs-core/page-tree";
import { loader } from "fumadocs-core/source";
import { defineDocs } from "fumadocs-mdx/macro";
import { i18n, locales, sourceLanguage, type Locale } from "./i18n";
import { docsContentRoute, docsImageRoute, docsRoute } from "./shared";

const docs = defineDocs({
  dir: "content/docs",
});

export const source = loader(docs.toFumadocsSource(), {
  baseUrl: docsRoute,
  i18n,
});

type Page = (typeof source)["$inferPage"];

/** The page that "read the docs" links open: the first one in sidebar order. */
export function getEntryUrl(locale: string) {
  return flattenTree(source.getPageTree(locale).children)[0].url;
}

/** False when a locale only shows the source page because its own version does not exist yet. */
export function isTranslated(page: Page, lang: Locale) {
  return (
    lang === sourceLanguage || !page.path.endsWith(`.${sourceLanguage}.mdx`)
  );
}

/** URLs of the language versions that exist, without the fallbacks. Search engines index only these. */
export function getLanguageUrls(slug: string[] | undefined) {
  const urls: Partial<Record<Locale, string>> = {};
  for (const lang of locales) {
    const page = source.getPage(slug, lang);
    if (page && isTranslated(page, lang)) urls[lang] = page.url;
  }
  return urls;
}

function getAssetUrl(page: Page, route: string, file: string) {
  const segments = [...page.slugs, file];

  return {
    segments,
    url:
      "/" +
      [page.locale, ...route.split("/"), ...segments].filter(Boolean).join("/"),
  };
}

export const getPageImageUrl = (page: Page) =>
  getAssetUrl(page, docsImageRoute, "image.png");

export const getPageMarkdownUrl = (page: Page) =>
  getAssetUrl(page, docsContentRoute, "content.md");

export async function getLLMText(page: Page) {
  return `# ${page.data.title} (${page.url})\n\n${await page.data.getText("processed")}`;
}
