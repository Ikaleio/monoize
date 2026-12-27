import { homeContent } from "@/lib/home-content";
import { locales, type Locale } from "@/lib/i18n";
import { renderShareCard } from "@/lib/share-card";

export const revalidate = false;

export async function GET(
  _req: Request,
  { params }: { params: Promise<{ lang: string }> },
) {
  const locale = (await params).lang as Locale;
  return renderShareCard({ title: homeContent[locale].hero.title, locale });
}

export function generateStaticParams() {
  return locales.map((lang) => ({ lang }));
}
