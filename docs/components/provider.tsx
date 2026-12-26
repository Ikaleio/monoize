"use client";
import type { ReactNode } from "react";
import { i18nProvider } from "fumadocs-ui/i18n";
import { RootProvider } from "fumadocs-ui/provider/next";
import SearchDialog from "@/components/search";
import { translations } from "@/lib/translations";

export function Provider({
  locale,
  children,
}: {
  locale: string;
  children: ReactNode;
}) {
  return (
    <RootProvider
      i18n={i18nProvider(translations, locale)}
      search={{ SearchDialog }}
      theme={{ hotKey: false }}
    >
      {children}
    </RootProvider>
  );
}
