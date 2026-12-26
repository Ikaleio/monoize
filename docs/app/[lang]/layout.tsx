import type { Metadata } from "next";
import type { ReactNode } from "react";
import { Provider } from "@/components/provider";
import { i18n } from "@/lib/i18n";
import { appName, siteUrl } from "@/lib/shared";
import "../global.css";

export const metadata: Metadata = {
  metadataBase: new URL(siteUrl),
  title: { default: appName, template: `%s · ${appName}` },
  icons: { icon: { url: "/monoize.svg", type: "image/svg+xml", sizes: "any" } },
};

export function generateStaticParams() {
  return i18n.languages.map((lang) => ({ lang }));
}

export default async function Layout({
  params,
  children,
}: {
  params: Promise<{ lang: string }>;
  children: ReactNode;
}) {
  const { lang } = await params;

  return (
    <html lang={lang} suppressHydrationWarning>
      <head>
        {/* Sarasa Mono SC, the console's code font. Loaded in slices by unicode-range. */}
        <link
          rel="stylesheet"
          href="https://fontsapi.zeoseven.com/159/main/result.css"
        />
      </head>
      <body className="flex min-h-screen flex-col">
        <Provider locale={lang}>{children}</Provider>
      </body>
    </html>
  );
}
