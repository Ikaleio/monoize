import type { ReactNode } from "react";
import { HomeLayout } from "fumadocs-ui/layouts/home";
import { homeContent } from "@/lib/home-content";
import type { Locale } from "@/lib/i18n";
import { baseOptions } from "@/lib/layout.shared";
import { repoUrl } from "@/lib/shared";
import { getEntryUrl } from "@/lib/source";

export default async function Layout({
  params,
  children,
}: {
  params: Promise<{ lang: string }>;
  children: ReactNode;
}) {
  const { lang } = await params;
  const { nav } = homeContent[lang as Locale];

  return (
    <HomeLayout
      {...baseOptions(lang)}
      links={[
        { text: nav.docs, url: getEntryUrl(lang) },
        { text: nav.clients, url: `/${lang}/docs/clients` },
        { text: nav.deploy, url: `/${lang}/docs/deploy` },
        { text: nav.errors, url: `/${lang}/docs/errors` },
        { text: nav.releases, url: `${repoUrl}/releases`, external: true },
      ]}
    >
      {children}
    </HomeLayout>
  );
}
