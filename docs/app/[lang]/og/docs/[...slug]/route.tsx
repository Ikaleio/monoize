import { notFound } from "next/navigation";
import { sourceLanguage, type Locale } from "@/lib/i18n";
import { renderShareCard } from "@/lib/share-card";
import { getPageImageUrl, isTranslated, source } from "@/lib/source";

export const revalidate = false;

export async function GET(
  _req: Request,
  { params }: { params: Promise<{ lang: string; slug: string[] }> },
) {
  const { lang, slug } = await params;
  const locale = lang as Locale;
  // remove the appended "image.png"
  const page = source.getPage(slug.slice(0, -1), lang);
  if (!page) notFound();

  return renderShareCard({
    title: page.data.title,
    description: page.data.description,
    locale: isTranslated(page, locale) ? locale : sourceLanguage,
  });
}

export function generateStaticParams() {
  return source.getLanguages().flatMap(({ language, pages }) =>
    pages.map((page) => ({
      lang: language,
      slug: getPageImageUrl(page).segments,
    })),
  );
}
