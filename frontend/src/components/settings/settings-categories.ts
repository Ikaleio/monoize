import * as features from "@/features";
import { MAIL_ENTRIES } from "./mail-entries";
import { SERVER_ENTRIES, type ServerSettingId } from "./server-entries";

/**
 * Category, group, and entry model for the system settings page.
 *
 * Order and ids are part of the UI contract defined in
 * `spec/system-settings-ui.spec.md` (SSU-1, SSU-1a, SSU-1b). Entries are the single
 * source of every row label, description, and numeric constraint, so search and the
 * change list always match what the page renders. Entry ids are linked from other pages
 * through `?setting=<id>` and MUST NOT be renamed.
 */
/** Navigation headings: settings of the whole site, then settings of one server node. */
export const SETTINGS_SECTIONS = [
  { id: "site", titleKey: "settings.sectionSite" },
  ...(features.serverSettings
    ? ([{ id: "server", titleKey: "settings.sectionServer" }] as const)
    : []),
] as const;

const SERVER_CATEGORIES = [
  {
    id: "server.resources",
    section: "server",
    titleKey: "runtime.resources",
    descriptionKey: "runtime.resourcesHint",
  },
  {
    id: "server.network",
    section: "server",
    titleKey: "runtime.network",
    descriptionKey: "runtime.networkHint",
  },
  {
    id: "server.websocket",
    section: "server",
    titleKey: "runtime.websocket",
    descriptionKey: "runtime.websocketHint",
  },
  {
    id: "server.image",
    section: "server",
    titleKey: "runtime.image",
    descriptionKey: "runtime.imageHint",
  },
  {
    id: "server.scripts",
    section: "server",
    titleKey: "runtime.scripts",
    descriptionKey: "runtime.scriptsHint",
  },
  {
    id: "server.logs",
    section: "server",
    titleKey: "runtime.logs",
    descriptionKey: "runtime.logsHint",
  },
  {
    id: "server.nodes",
    section: "server",
    titleKey: "runtime.nodes",
    descriptionKey: "runtime.nodesHint",
  },
] as const;

const ALL_CATEGORIES = [
  {
    id: "app",
    section: "site",
    titleKey: "settings.categoryApp",
    descriptionKey: "settings.categoryAppDescription",
  },
  {
    id: "site",
    section: "site",
    titleKey: "settings.categorySite",
    descriptionKey: "settings.categorySiteDescription",
  },
  {
    id: "access",
    section: "site",
    titleKey: "settings.categoryAccess",
    descriptionKey: "settings.categoryAccessDescription",
  },
  {
    id: "mail",
    section: "site",
    titleKey: "mail.title",
    descriptionKey: "mail.description",
  },
  {
    id: "models",
    section: "site",
    titleKey: "settings.categoryModels",
    descriptionKey: "settings.categoryModelsDescription",
  },
  {
    id: "transforms",
    section: "site",
    titleKey: "settings.categoryTransforms",
    descriptionKey: "settings.categoryTransformsDescription",
  },
  {
    id: "routing",
    section: "site",
    titleKey: "settings.categoryRouting",
    descriptionKey: "settings.categoryRoutingDescription",
  },
  {
    id: "billing",
    section: "site",
    titleKey: "settings.categoryBilling",
    descriptionKey: "settings.categoryBillingDescription",
  },
  {
    id: "privacy",
    section: "site",
    titleKey: features.capture
      ? "settings.categoryPrivacy"
      : "settings.categoryPrivacyOnly",
    descriptionKey: "settings.categoryPrivacyDescription",
  },
  ...(features.serverSettings ? SERVER_CATEGORIES : []),
] as const;

export type SettingsCategory = (typeof ALL_CATEGORIES)[number];
export type SettingsCategoryId = SettingsCategory["id"];

/**
 * A row group renders its entries as rows on one `Card`; an editor group (`editor`)
 * renders one self-framed editor without a `Card` (SSU-1a).
 */
export interface SettingsGroup {
  category: SettingsCategoryId;
  titleKey?: string;
  descriptionKey?: string;
  editor?: true;
}

const SERVER_ROW_GROUPS = {
  "server.resources": {
    category: "server.resources",
    descriptionKey: "runtime.resourcesHint",
  },
  "server.network": {
    category: "server.network",
    descriptionKey: "runtime.networkHint",
  },
  "server.websocket": {
    category: "server.websocket",
    descriptionKey: "runtime.websocketHint",
  },
  "server.image": {
    category: "server.image",
    descriptionKey: "runtime.imageHint",
  },
  "server.scripts": {
    category: "server.scripts",
    descriptionKey: "runtime.scriptsHint",
  },
  "server.logs": {
    category: "server.logs",
    descriptionKey: "runtime.logsHint",
  },
  "server.nodes": {
    category: "server.nodes",
    descriptionKey: "runtime.nodesHint",
  },
} as const satisfies Record<string, SettingsGroup>;

export const SETTINGS_GROUPS = {
  app: { category: "app" },
  mail: { category: "mail", descriptionKey: "mail.description" },
  site: { category: "site" },
  "site.dashboard": {
    category: "site",
    titleKey: "settings.dashboardPerformanceTitle",
    editor: true,
  },
  "access.registration": {
    category: "access",
    titleKey: "settings.registration",
  },
  "access.session": {
    category: "access",
    titleKey: "settings.sessionSecurity",
  },
  "access.cap": {
    category: "access",
    titleKey: "settings.externalCap",
    descriptionKey: "settings.externalCapDescription",
  },
  "models.codex": {
    category: "models",
    titleKey: "settings.codexModels",
    descriptionKey: "settings.codexModelsDescription",
    editor: true,
  },
  "models.suffix": {
    category: "models",
    titleKey: "settings.reasoningSuffixMap",
    descriptionKey: "settings.reasoningSuffixMapDescription",
    editor: true,
  },
  "models.redirects": {
    category: "models",
    titleKey: "settings.globalModelRedirects",
    descriptionKey: "settings.globalModelRedirectsDescription",
    editor: true,
  },
  "transforms.media": { category: "transforms", editor: true },
  "transforms.ssrf": {
    category: "transforms",
    titleKey: "settings.ssrfProtectionGroup",
    descriptionKey: "settings.ssrfProtectionGroupDescription",
  },
  "transforms.wire": { category: "transforms", editor: true },
  "transforms.capabilities": { category: "transforms", editor: true },
  transforms: { category: "transforms", editor: true },
  "routing.affinity": {
    category: "routing",
    titleKey: "settings.affinityRouting",
  },
  "routing.probe": {
    category: "routing",
    titleKey: "settings.groupActiveProbe",
  },
  "routing.passive": {
    category: "routing",
    titleKey: "settings.groupPassiveBreaker",
  },
  "routing.timeouts": {
    category: "routing",
    titleKey: "settings.groupTimeouts",
  },
  billing: { category: "billing" },
  privacy: { category: "privacy" },
  ...(features.serverSettings
    ? SERVER_ROW_GROUPS
    : ({} as typeof SERVER_ROW_GROUPS)),
} as const satisfies Record<string, SettingsGroup>;

export type SettingsGroupId = keyof typeof SETTINGS_GROUPS;

export interface SettingEntry {
  /** Row DOM id suffix; also the control id for single-control rows. */
  id: string;
  group: SettingsGroupId;
  /** i18n key of the visible label. */
  labelKey?: string;
  descriptionKey?: string;
  /**
   * Extra searchable text keys: editor help text, and for editor entries the group
   * description, which is the only prose describing the editor.
   */
  helpKeys?: readonly string[];
  /** i18n key of search synonyms that appear in neither label nor description (SSU-16a). */
  keywordsKey?: string;
  /** Lower bound of a numeric entry (SSU-2b). */
  min?: number;
  /** i18n key of the unit suffix of a numeric entry (SSU-2b). */
  unitKey?: string;
  /** API field names, matched verbatim by search. */
  fields: readonly string[];
  /** Stored by each server node instead of in `SystemSettings`. */
  server?: boolean;
  /** Folded while its value is the default. */
  advanced?: boolean;
}

/** Settings of the window and its service. They are not part of `SystemSettings`. */
const APP_ENTRIES = features.shell
  ? ([
      {
        id: "app_language",
        group: "app",
        labelKey: "settings.language",
        fields: [],
      },
      {
        id: "app_theme",
        group: "app",
        labelKey: "settings.appearance",
        fields: [],
      },
      {
        id: "app_login",
        group: "app",
        labelKey: "settings.startAtLogin",
        fields: [],
      },
      {
        id: "app_listen",
        group: "app",
        labelKey: "settings.listenAddress",
        descriptionKey: "settings.listenAddressDescription",
        fields: ["listen"],
      },
      {
        id: "app_update",
        group: "app",
        labelKey: "update.title",
        fields: [],
      },
      {
        id: "app_config_file",
        group: "app",
        labelKey: "settings.configFile",
        fields: [],
      },
    ] as const satisfies readonly SettingEntry[])
  : [];

const SITE_ENTRIES = [
  ...MAIL_ENTRIES,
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
  {
    id: "registration_mode",
    group: "access.registration",
    labelKey: "settings.registrationMode",
    descriptionKey: "settings.registrationModeHelp",
    keywordsKey: "settings.keywordsRegistration",
    fields: ["registration_mode"],
  },
  {
    id: "oauth_only_registration",
    group: "access.registration",
    labelKey: "settings.oauthOnlyRegistration",
    descriptionKey: "settings.oauthOnlyRegistrationDescription",
    keywordsKey: "settings.keywordsRegistration",
    fields: ["oauth_only_registration"],
  },
  {
    id: "captcha_enabled",
    group: "access.session",
    labelKey: "settings.captchaEnabled",
    descriptionKey: "settings.captchaEnabledDescription",
    keywordsKey: "settings.keywordsCaptcha",
    fields: ["captcha_enabled"],
  },
  {
    id: "session_ttl_days",
    group: "access.session",
    labelKey: "settings.sessionDuration",
    descriptionKey: "settings.sessionDurationDescription",
    keywordsKey: "settings.keywordsSession",
    min: 1,
    unitKey: "settings.unitDays",
    fields: ["session_ttl_days"],
  },
  {
    id: "api_key_max_per_user",
    group: "access.session",
    labelKey: "settings.maxApiKeys",
    descriptionKey: "settings.maxApiKeysDescription",
    keywordsKey: "settings.keywordsApiKeyLimit",
    min: 1,
    fields: ["api_key_max_per_user"],
  },
  {
    id: "codex_model_ids",
    group: "models.codex",
    helpKeys: [
      "settings.codexModelsDescription",
      "settings.codexModelsCompatibilityHelp",
    ],
    fields: ["codex_model_ids"],
  },
  {
    id: "reasoning_suffix_map",
    group: "models.suffix",
    helpKeys: [
      "settings.reasoningSuffixMapDescription",
      "settings.effortValues",
    ],
    keywordsKey: "settings.keywordsReasoning",
    fields: ["reasoning_suffix_map"],
  },
  {
    id: "global_model_redirects",
    group: "models.redirects",
    helpKeys: [
      "settings.globalModelRedirectsDescription",
      "settings.globalModelRedirectsHelp",
    ],
    keywordsKey: "settings.keywordsRedirects",
    fields: ["global_model_redirects"],
  },
  {
    id: "global_media_policy",
    group: "transforms.media",
    labelKey: "policies.media.title",
    descriptionKey: "policies.media.description",
    fields: ["global_media_policy"],
  },
  {
    id: "monoize_ssrf_protection_enabled",
    group: "transforms.ssrf",
    labelKey: "settings.ssrfProtectionEnabled",
    descriptionKey: "settings.ssrfProtectionEnabledDescription",
    keywordsKey: "settings.keywordsSsrf",
    fields: ["monoize_ssrf_protection_enabled"],
  },
  {
    id: "monoize_ssrf_allowlist",
    group: "transforms.ssrf",
    labelKey: "settings.ssrfAllowlist",
    descriptionKey: "settings.ssrfAllowlistDescription",
    keywordsKey: "settings.keywordsSsrf",
    fields: ["monoize_ssrf_allowlist"],
  },
  {
    id: "global_downstream_wire",
    group: "transforms.wire",
    labelKey: "policies.wire.title",
    descriptionKey: "policies.wire.description",
    fields: ["global_downstream_wire"],
  },
  {
    id: "global_capability_overrides",
    group: "transforms.capabilities",
    labelKey: "policies.capabilities.title",
    descriptionKey: "policies.capabilities.description",
    fields: ["global_capability_overrides"],
  },
  {
    id: "global_transforms",
    group: "transforms",
    labelKey: "settings.globalTransforms",
    helpKeys: [
      "settings.categoryTransformsDescription",
      "settings.globalTransformsHelp",
    ],
    fields: ["global_transforms"],
  },
  {
    id: "monoize_affinity_enabled",
    group: "routing.affinity",
    labelKey: "settings.affinityEnabled",
    descriptionKey: "settings.affinityEnabledDescription",
    keywordsKey: "settings.keywordsAffinity",
    fields: ["monoize_affinity_enabled"],
  },
  {
    id: "monoize_affinity_failback_mode",
    group: "routing.affinity",
    labelKey: "settings.affinityFailbackMode",
    descriptionKey: "settings.affinityFailbackModeDescription",
    fields: ["monoize_affinity_failback_mode"],
  },
  {
    id: "monoize_affinity_idle_ttl_seconds",
    group: "routing.affinity",
    labelKey: "settings.affinityIdleTtlSeconds",
    descriptionKey: "settings.affinityIdleTtlSecondsDescription",
    min: 1,
    unitKey: "settings.unitSeconds",
    fields: ["monoize_affinity_idle_ttl_seconds"],
  },
  {
    id: "monoize_affinity_failback_delay_seconds",
    group: "routing.affinity",
    labelKey: "settings.affinityFailbackDelaySeconds",
    descriptionKey: "settings.affinityFailbackDelaySecondsDescription",
    min: 0,
    unitKey: "settings.unitSeconds",
    fields: ["monoize_affinity_failback_delay_seconds"],
  },
  {
    id: "monoize_active_probe_interval_seconds",
    group: "routing.probe",
    labelKey: "settings.activeProbeIntervalSeconds",
    descriptionKey: "settings.activeProbeIntervalSecondsDescription",
    keywordsKey: "settings.keywordsProbe",
    min: 1,
    unitKey: "settings.unitSeconds",
    fields: ["monoize_active_probe_interval_seconds"],
  },
  {
    id: "monoize_active_probe_success_threshold",
    group: "routing.probe",
    labelKey: "settings.activeProbeSuccessThreshold",
    descriptionKey: "settings.activeProbeSuccessThresholdDescription",
    keywordsKey: "settings.keywordsProbe",
    min: 1,
    unitKey: "settings.unitTimes",
    fields: ["monoize_active_probe_success_threshold"],
  },
  {
    id: "monoize_active_probe_model",
    group: "routing.probe",
    labelKey: "settings.activeProbeModel",
    descriptionKey: "settings.activeProbeModelDescription",
    keywordsKey: "settings.keywordsProbe",
    fields: ["monoize_active_probe_model"],
  },
  {
    id: "monoize_active_probe_stream",
    group: "routing.probe",
    labelKey: "settings.activeProbeStream",
    descriptionKey: "settings.activeProbeStreamDescription",
    keywordsKey: "settings.keywordsProbe",
    fields: ["monoize_active_probe_stream"],
  },
  {
    id: "monoize_passive_failure_threshold",
    group: "routing.passive",
    labelKey: "settings.passiveFailureThreshold",
    descriptionKey: "settings.passiveFailureThresholdDescription",
    keywordsKey: "settings.keywordsBreaker",
    min: 1,
    unitKey: "settings.unitTimes",
    fields: ["monoize_passive_failure_threshold"],
  },
  {
    id: "monoize_passive_cooldown_seconds",
    group: "routing.passive",
    labelKey: "settings.passiveCooldownSeconds",
    descriptionKey: "settings.passiveCooldownSecondsDescription",
    keywordsKey: "settings.keywordsBreaker",
    min: 1,
    unitKey: "settings.unitSeconds",
    fields: ["monoize_passive_cooldown_seconds"],
  },
  {
    id: "monoize_passive_window_seconds",
    group: "routing.passive",
    labelKey: "settings.passiveWindowSeconds",
    descriptionKey: "settings.passiveWindowSecondsDescription",
    keywordsKey: "settings.keywordsBreaker",
    min: 1,
    unitKey: "settings.unitSeconds",
    fields: ["monoize_passive_window_seconds"],
  },
  {
    id: "monoize_honor_rate_limit",
    group: "routing.passive",
    labelKey: "settings.honorRateLimit",
    descriptionKey: "settings.honorRateLimitDescription",
    keywordsKey: "settings.keywordsBreaker",
    fields: ["monoize_honor_rate_limit"],
  },
  {
    id: "monoize_passive_rate_limit_cooldown_seconds",
    group: "routing.passive",
    labelKey: "settings.passiveRateLimitCooldownSeconds",
    descriptionKey: "settings.passiveRateLimitCooldownSecondsDescription",
    keywordsKey: "settings.keywordsBreaker",
    min: 1,
    unitKey: "settings.unitSeconds",
    fields: ["monoize_passive_rate_limit_cooldown_seconds"],
  },
  {
    id: "monoize_failure_classification_rules",
    group: "routing.passive",
    labelKey: "settings.failureClassificationRules",
    descriptionKey: "settings.failureClassificationRulesDescription",
    keywordsKey: "settings.keywordsBreaker",
    fields: ["monoize_failure_classification_rules"],
  },
  {
    id: "monoize_request_timeout_ms",
    group: "routing.timeouts",
    labelKey: "settings.requestTimeoutMs",
    descriptionKey: "settings.requestTimeoutMsDescription",
    keywordsKey: "settings.keywordsTimeout",
    min: 1,
    unitKey: "settings.unitMilliseconds",
    fields: ["monoize_request_timeout_ms"],
  },
  {
    id: "monoize_stream_idle_timeout_ms",
    group: "routing.timeouts",
    labelKey: "settings.streamIdleTimeoutMs",
    descriptionKey: "settings.streamIdleTimeoutMsDescription",
    keywordsKey: "settings.keywordsTimeout",
    min: 1,
    unitKey: "settings.unitMilliseconds",
    fields: ["monoize_stream_idle_timeout_ms"],
  },
  {
    id: "monoize_disconnect_mode",
    group: "billing",
    labelKey: "settings.disconnectMode",
    descriptionKey: "settings.disconnectModeDescription",
    keywordsKey: "settings.keywordsDisconnect",
    fields: ["monoize_disconnect_mode"],
  },
  {
    id: "allow_free_when_unpriced",
    group: "billing",
    labelKey: "settings.allowFreeWhenUnpriced",
    descriptionKey: "settings.allowFreeWhenUnpricedDescription",
    keywordsKey: "settings.keywordsBilling",
    fields: ["allow_free_when_unpriced"],
  },
  {
    id: "allow_free_when_missing_usage",
    group: "billing",
    labelKey: "settings.allowFreeWhenMissingUsage",
    descriptionKey: "settings.allowFreeWhenMissingUsageDescription",
    keywordsKey: "settings.keywordsBilling",
    fields: ["allow_free_when_missing_usage"],
  },
  {
    id: "monoize_request_capture_enabled",
    group: "privacy",
    labelKey: "settings.requestCaptureEnabled",
    descriptionKey: "settings.requestCaptureEnabledDescription",
    keywordsKey: "settings.keywordsCapture",
    fields: ["monoize_request_capture_enabled"],
  },
  {
    id: "monoize_request_capture_max_total_bytes",
    group: "privacy",
    labelKey: "settings.requestCaptureMaxTotalMib",
    descriptionKey: "settings.requestCaptureMaxTotalMibDescription",
    keywordsKey: "settings.keywordsCapture",
    min: 0,
    unitKey: "settings.unitMib",
    fields: ["monoize_request_capture_max_total_bytes"],
  },
  {
    id: "monoize_mask_sensitive_info",
    group: "privacy",
    labelKey: "settings.maskSensitiveInfo",
    descriptionKey: "settings.maskSensitiveInfoDescription",
    keywordsKey: "settings.keywordsMask",
    fields: ["monoize_mask_sensitive_info"],
  },
] as const satisfies readonly SettingEntry[];

export type SettingEntryId =
  | (typeof APP_ENTRIES)[number]["id"]
  | (typeof SITE_ENTRIES)[number]["id"]
  | ServerSettingId;

/** The entries that this build has. A category without any is left out too. */
export const SETTING_ENTRIES: readonly SettingEntry[] = [
  ...APP_ENTRIES,
  ...SITE_ENTRIES,
  ...(features.serverSettings ? SERVER_ENTRIES : []),
].filter(({ id }) => features.settingEntries?.includes(id) ?? true);
export const SETTINGS_CATEGORIES = ALL_CATEGORIES.filter(({ id }) =>
  SETTING_ENTRIES.some((entry) => categoryOfGroup(entry.group) === id),
);
export const SETTINGS_CATEGORY_IDS = SETTINGS_CATEGORIES.map(
  (category) => category.id,
);

const ENTRY_BY_ID = new Map<string, SettingEntry>(
  SETTING_ENTRIES.map((entry) => [entry.id, entry]),
);

export function getSettingEntry(id: SettingEntryId): SettingEntry {
  return ENTRY_BY_ID.get(id)!;
}

export function findSettingEntry(id: string): SettingEntry | undefined {
  return ENTRY_BY_ID.get(id);
}

export function categoryOfGroup(group: SettingsGroupId): SettingsCategoryId {
  return SETTINGS_GROUPS[group].category;
}
