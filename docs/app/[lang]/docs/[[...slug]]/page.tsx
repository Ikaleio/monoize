import type { Metadata } from "next";
import { notFound } from "next/navigation";
import { Callout } from "fumadocs-ui/components/callout";
import {
  DocsBody,
  DocsDescription,
  DocsPage,
  DocsTitle,
  MarkdownCopyButton,
  ViewOptionsPopover,
} from "fumadocs-ui/layouts/docs/page";
import { createRelativeLink } from "fumadocs-ui/mdx";
import { getMDXComponents } from "@/components/mdx";
import { sourceLanguage, untranslatedNotice, type Locale } from "@/lib/i18n";
import { repoUrl } from "@/lib/shared";
import {
  getLanguageUrls,
  getPageImageUrl,
  getPageMarkdownUrl,
  isTranslated,
  source,
} from "@/lib/source";

interface PageParams {
  params: Promise<{ lang: Locale; slug?: string[] }>;
}

const quietAction =
  "border-transparent bg-transparent text-fd-muted-foreground hover:text-fd-foreground";

export default async function Page(props: PageParams) {
  const { lang, slug } = await props.params;
  const page = source.getPage(slug, lang);
  if (!page) notFound();

  const { body: MDX, toc } = await page.data.load();
  const markdownUrl = getPageMarkdownUrl(page).url;
  const translated = isTranslated(page, lang);
  const contentLang = translated ? lang : sourceLanguage;

  return (
    <DocsPage toc={toc} className="max-w-[46rem]">
      <header className="flex flex-wrap items-start justify-between gap-x-6 gap-y-3">
        <div lang={contentLang} className="min-w-0 flex-[1_1_20rem]">
          <DocsTitle className="font-display text-3xl leading-snug">
            {page.data.title}
          </DocsTitle>
          <DocsDescription className="mt-2 mb-0 text-base leading-relaxed">
            {page.data.description}
          </DocsDescription>
        </div>
        <div className="-mx-2 flex items-center md:pt-1.5">
          <MarkdownCopyButton
            markdownUrl={markdownUrl}
            className={quietAction}
          />
          <ViewOptionsPopover
            markdownUrl={markdownUrl}
            githubUrl={`${repoUrl}/blob/master/docs/content/docs/${page.path}`}
            className={quietAction}
          />
        </div>
      </header>
      {lang !== sourceLanguage && !translated && (
        <Callout type="info">{untranslatedNotice[lang]}</Callout>
      )}
      <DocsBody lang={contentLang} className="mt-4">
        <MDX
          components={getMDXComponents({
            // Lets pages link to each other by relative file path.
            a: createRelativeLink(source, page),
          })}
        />
      </DocsBody>
    </DocsPage>
  );
}

export async function generateStaticParams() {
  return source.generateParams();
}

export async function generateMetadata(props: PageParams): Promise<Metadata> {
  const { lang, slug } = await props.params;
  const page = source.getPage(slug, lang);
  if (!page) notFound();
  const languages = getLanguageUrls(slug);

  return {
    title: page.data.title,
    description: page.data.description,
    alternates: {
      // An untranslated page repeats the source page, so it points search engines there.
      canonical: languages[lang] ?? languages[sourceLanguage],
      languages,
    },
    openGraph: {
      images: getPageImageUrl(page).url,
    },
  };
}
