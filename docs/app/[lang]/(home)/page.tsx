import type { Metadata } from "next";
import Link from "next/link";
import { ConsoleTasks } from "@/components/home/console-tasks";
import { Contents } from "@/components/home/contents";
import { Hero } from "@/components/home/hero";
import { Screenshot } from "@/components/home/screenshot";
import { homeContent } from "@/lib/home-content";
import { homeLanguageUrls, type Locale } from "@/lib/i18n";
import { getEntryUrl } from "@/lib/source";

interface HomeParams {
  params: Promise<{ lang: Locale }>;
}

export default async function HomePage({ params }: HomeParams) {
  const { lang } = await params;
  const content = homeContent[lang];

  return (
    <>
      <Hero
        content={content.hero}
        startUrl={getEntryUrl(lang)}
        endpointsUrl={`/${lang}/docs/endpoints`}
        setupUrl={`/${lang}/docs/websocket`}
      />

      <div className="mx-auto w-full max-w-(--fd-layout-width) px-4 pt-16 pb-20 md:pt-20">
        <section>
          <h2 className="font-display text-2xl font-semibold sm:text-3xl">
            {content.console.title}
          </h2>
          <p className="mt-3 max-w-2xl leading-relaxed text-pretty text-fd-muted-foreground">
            {content.console.text}
          </p>
          <div className="mt-6 overflow-hidden rounded-xl border">
            {/* On phones, crop the sidebar and zoom into the numbers instead of shrinking the window. */}
            <Screenshot
              name="dashboard"
              alt={content.console.text}
              locale={lang}
              width={2240}
              height={1400}
              className="max-md:ms-[-37%] max-md:w-[185%] max-md:max-w-none"
            />
          </div>
          <ConsoleTasks content={content.console} locale={lang} />
        </section>

        <ul className="mt-16 grid gap-x-10 sm:grid-cols-2 md:mt-20 lg:grid-cols-3">
          {content.features.map((feature) => (
            <li key={feature.page} className="border-t py-6">
              <h2 className="font-display text-xl font-semibold">
                <Link
                  href={`/${lang}/docs/${feature.page}`}
                  className="transition-colors hover:text-fd-primary"
                >
                  {feature.title}
                </Link>
              </h2>
              <p className="mt-2 leading-relaxed text-pretty text-fd-muted-foreground">
                {feature.text}
              </p>
            </li>
          ))}
        </ul>

        <div className="mt-16 md:mt-20">
          <Contents locale={lang} title={content.contents} />
        </div>
      </div>
    </>
  );
}

export async function generateMetadata({
  params,
}: HomeParams): Promise<Metadata> {
  const { lang } = await params;

  return {
    description: homeContent[lang].hero.description,
    alternates: {
      canonical: homeLanguageUrls[lang],
      languages: homeLanguageUrls,
    },
    openGraph: {
      images: `/${lang}/og/home.png`,
    },
  };
}
