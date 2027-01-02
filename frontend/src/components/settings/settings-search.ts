import { createContext, useContext } from "react";
import type { TFunction } from "i18next";

import * as features from "@/features";
import {
  SETTING_ENTRIES,
  SETTINGS_CATEGORIES,
  SETTINGS_GROUPS,
  type SettingsGroup,
  type SettingsCategoryId,
  type SettingsGroupId,
} from "./settings-categories";

const SHOWN = new Set(SETTING_ENTRIES.map((entry) => entry.id));
const ENTRY_IDS_BY_GROUP = new Map<SettingsGroupId, string[]>();
for (const entry of SETTING_ENTRIES) {
  ENTRY_IDS_BY_GROUP.set(entry.group, [...(ENTRY_IDS_BY_GROUP.get(entry.group) ?? []), entry.id]);
}

export interface SettingsLink {
  to: string;
  labelKey: string;
  descriptionKey: string;
  keywordsKey: string;
}

/** Settings that people look for here although they live on the payments page. */
export const PAYMENT_LINKS: readonly SettingsLink[] = features.billing ? [
  {
    to: "/dashboard/payments",
    labelKey: "settings.linkPaymentChannels",
    descriptionKey: "settings.linkPaymentChannelsDescription",
    keywordsKey: "settings.keywordsPaymentChannels",
  },
  {
    to: "/dashboard/payments?tab=settings",
    labelKey: "settings.linkRecharge",
    descriptionKey: "settings.linkRechargeDescription",
    keywordsKey: "settings.keywordsRecharge",
  },
] : [];

export interface SettingsSearchResult {
  entryIds: ReadonlySet<string>;
  countByCategory: ReadonlyMap<SettingsCategoryId, number>;
  links: readonly SettingsLink[];
}

export function normalizeSettingsQuery(query: string): string {
  return query.trim().toLocaleLowerCase();
}

/**
 * Matches entries whose search text contains every whitespace-separated token of
 * `normalizedQuery` (SSU-16). The search text covers translated labels, descriptions,
 * help text, search keywords, group and category titles, plus raw API field names.
 */
export function matchSettingEntries(normalizedQuery: string, t: TFunction): SettingsSearchResult {
  const tokens = normalizedQuery.split(/\s+/);
  const entryIds = new Set<string>();
  const countByCategory = new Map<SettingsCategoryId, number>();

  for (const entry of SETTING_ENTRIES) {
    const group: SettingsGroup = SETTINGS_GROUPS[entry.group];
    const category = SETTINGS_CATEGORIES.find((item) => item.id === group.category)!;
    const text = [
      entry.labelKey && t(entry.labelKey),
      entry.descriptionKey && t(entry.descriptionKey),
      ...(entry.helpKeys ?? []).map((key) => t(key)),
      entry.keywordsKey && t(entry.keywordsKey),
      group.titleKey && t(group.titleKey),
      t(category.titleKey),
      ...entry.fields,
    ]
      .filter(Boolean)
      .join("\n")
      .toLocaleLowerCase();

    // Keep the HTTPS recommendation visible when editing the address in search results.
    const besideOrigin = entry.id === "cookie_secure" && entryIds.has("site_public_origin");
    if (besideOrigin || tokens.every((token) => text.includes(token))) {
      entryIds.add(entry.id);
      countByCategory.set(group.category, (countByCategory.get(group.category) ?? 0) + 1);
    }
  }

  const links = PAYMENT_LINKS.filter((link) => {
    const text = [link.labelKey, link.descriptionKey, link.keywordsKey]
      .map((key) => t(key))
      .join("\n")
      .toLocaleLowerCase();
    return tokens.every((token) => text.includes(token));
  });

  return { entryIds, countByCategory, links };
}

/** Matching entry ids while searching; `null` in browse mode, where every entry renders. */
export const SettingsSearchContext = createContext<ReadonlySet<string> | null>(null);

export function useEntryVisible(id: string): boolean {
  const matches = useContext(SettingsSearchContext);
  return SHOWN.has(id) && (matches === null || matches.has(id));
}

export function useGroupVisible(group: SettingsGroupId): boolean {
  const matches = useContext(SettingsSearchContext);
  return (ENTRY_IDS_BY_GROUP.get(group) ?? []).some((id) => matches === null || matches.has(id));
}
