import type { SettingEntry } from "./settings-categories";

export const SITE_INFO_ENTRIES = [
  {
    id: "site_name",
    group: "site",
    labelKey: "settings.siteName",
    descriptionKey: "settings.siteNameDescription",
    keywordsKey: "settings.keywordsSiteName",
    fields: ["site_name"],
  },
  {
    id: "site_description",
    group: "site",
    labelKey: "settings.siteDescription",
    descriptionKey: "settings.siteDescriptionDescription",
    keywordsKey: "settings.keywordsSiteDescription",
    fields: ["site_description"],
  },
  {
    id: "site_public_origin",
    group: "site",
    labelKey: "settings.sitePublicOrigin",
    descriptionKey: "settings.sitePublicOriginDescription",
    fields: ["site_public_origin"],
  },
  {
    id: "cookie_secure",
    group: "site",
    labelKey: "settings.cookieSecure",
    descriptionKey: "settings.cookieSecureDescription",
    helpKeys: [
      "settings.sitePublicOrigin",
      "settings.cookieSecureRecommendation",
    ],
    fields: ["cookie_secure"],
  },
  {
    id: "api_base_url",
    group: "site",
    labelKey: "settings.apiBaseUrl",
    descriptionKey: "settings.apiBaseUrlDescription",
    fields: ["api_base_url"],
  },
  {
    id: "check_updates",
    group: "site",
    labelKey: "settings.checkUpdates",
    descriptionKey: "settings.checkUpdatesDescription",
    fields: ["check_updates"],
  },
  {
    id: "dashboard_performance_targets",
    group: "site.dashboard",
    helpKeys: [
      "settings.dashboardPerformanceDescription",
      "settings.dashboardPerformanceGroups",
      "settings.dashboardPerformanceModels",
    ],
    fields: [
      "dashboard_performance_group_ids",
      "dashboard_performance_model_ids",
    ],
  },
] as const satisfies readonly SettingEntry[];
