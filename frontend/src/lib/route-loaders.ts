import { createElement, lazy, type ComponentType } from "react";

interface PreloadableRoute<P extends object> {
  Component: ComponentType<P>;
  preload: () => Promise<{ default: ComponentType<P> }>;
}

/**
 * Wrap a dynamic page import so preloading resolves the module ahead of render
 * and subsequent navigation renders synchronously without flashing Suspense.
 */
function createPreloadable<P extends object>(
  loader: () => Promise<{ default: ComponentType<P> }>,
): PreloadableRoute<P> {
  let resolved: ComponentType<P> | null = null;
  let pending: Promise<{ default: ComponentType<P> }> | null = null;

  const preload = () => {
    if (resolved) return Promise.resolve({ default: resolved });
    if (!pending) {
      pending = loader()
        .then((mod) => {
          resolved = mod.default;
          return mod;
        })
        .catch((err) => {
          pending = null;
          throw err;
        });
    }
    return pending;
  };

  const LazyComponent = lazy(preload);

  const Component: ComponentType<P> = (props) =>
    createElement(resolved ?? LazyComponent, props);

  return { Component, preload };
}

const loginRoute = createPreloadable(() =>
  import("@/pages/login").then((m) => ({ default: m.LoginPage })),
);
const adminDashboardRoute = createPreloadable(() =>
  import("@/pages/admin-dashboard").then((m) => ({
    default: m.AdminDashboardPage,
  })),
);
const providersRoute = createPreloadable(() =>
  import("@/pages/providers").then((m) => ({ default: m.ProvidersPage })),
);
const apiKeysRoute = createPreloadable(() =>
  import("@/pages/api-keys").then((m) => ({ default: m.ApiKeysPage })),
);
const announcementsRoute = createPreloadable(
  () => import("@/pages/announcements"),
);
const usersRoute = createPreloadable(() =>
  import("@/pages/users").then((m) => ({ default: m.UsersPage })),
);
const groupsRoute = createPreloadable(() =>
  import("@/pages/groups").then((m) => ({ default: m.GroupsPage })),
);
const billingPlansRoute = createPreloadable(() =>
  import("@/pages/billing-plans").then((m) => ({
    default: m.BillingPlansPage,
  })),
);
const runtimeSettingsRoute = createPreloadable(
  () => import("@/pages/runtime-settings"),
);
const settingsRoute = createPreloadable(() =>
  import("@/pages/settings").then((m) => ({ default: m.SettingsPage })),
);
const userSettingsRoute = createPreloadable(() =>
  import("@/pages/user-settings").then((m) => ({
    default: m.UserSettingsPage,
  })),
);
const playgroundRoute = createPreloadable(() =>
  import("@/pages/playground").then((m) => ({ default: m.PlaygroundPage })),
);
const requestLogsRoute = createPreloadable(() =>
  import("@/pages/request-logs").then((m) => ({ default: m.RequestLogsPage })),
);
const modelPricingRoute = createPreloadable(() =>
  import("@/pages/model-pricing").then((m) => ({
    default: m.ModelPricingPage,
  })),
);
const capabilitiesRoute = createPreloadable(() =>
  import("@/pages/capabilities").then((m) => ({ default: m.CapabilitiesPage })),
);
const modelMarketplaceRoute = createPreloadable(() =>
  import("@/pages/model-marketplace").then((m) => ({
    default: m.ModelMarketplacePage,
  })),
);
const customTransformsRoute = createPreloadable(() =>
  import("@/pages/custom-transforms").then((m) => ({
    default: m.CustomTransformsPage,
  })),
);
const walletRoute = createPreloadable(() =>
  import("@/pages/wallet").then((m) => ({ default: m.WalletPage })),
);
const paymentsRoute = createPreloadable(() =>
  import("@/pages/payments").then((m) => ({ default: m.PaymentsPage })),
);
const notFoundRoute = createPreloadable(() =>
  import("@/pages/not-found").then((m) => ({ default: m.NotFoundPage })),
);

export const LoginPage = loginRoute.Component;
export const AdminDashboardPage = adminDashboardRoute.Component;
export const ProvidersPage = providersRoute.Component;
export const ApiKeysPage = apiKeysRoute.Component;
export const AnnouncementsPage = announcementsRoute.Component;
export const UsersPage = usersRoute.Component;
export const GroupsPage = groupsRoute.Component;
export const BillingPlansPage = billingPlansRoute.Component;
export const RuntimeSettingsPage = runtimeSettingsRoute.Component;
export const SettingsPage = settingsRoute.Component;
export const UserSettingsPage = userSettingsRoute.Component;
export const PlaygroundPage = playgroundRoute.Component;
export const RequestLogsPage = requestLogsRoute.Component;
export const ModelPricingPage = modelPricingRoute.Component;
export const CapabilitiesPage = capabilitiesRoute.Component;
export const ModelMarketplacePage = modelMarketplaceRoute.Component;
export const CustomTransformsPage = customTransformsRoute.Component;
export const WalletPage = walletRoute.Component;
export const PaymentsPage = paymentsRoute.Component;
export const NotFoundPage = notFoundRoute.Component;

const ROUTE_PRELOADERS: Record<string, () => Promise<unknown>> = {
  "/login": loginRoute.preload,
  "/dashboard/tokens": apiKeysRoute.preload,
  "/dashboard/wallet": walletRoute.preload,
  "/dashboard/logs": requestLogsRoute.preload,
  "/dashboard/announcements": announcementsRoute.preload,
  "/dashboard/playground": playgroundRoute.preload,
  "/dashboard/marketplace": modelMarketplaceRoute.preload,
  "/dashboard/admin": adminDashboardRoute.preload,
  "/dashboard/providers": providersRoute.preload,
  "/dashboard/groups": groupsRoute.preload,
  "/dashboard/custom-transforms": customTransformsRoute.preload,
  "/dashboard/models": modelPricingRoute.preload,
  "/dashboard/capabilities": capabilitiesRoute.preload,
  "/dashboard/plans": billingPlansRoute.preload,
  "/dashboard/payments": paymentsRoute.preload,
  "/dashboard/users": usersRoute.preload,
  "/dashboard/admin-announcements": announcementsRoute.preload,
  "/dashboard/admin-settings/runtime": runtimeSettingsRoute.preload,
  "/dashboard/admin-settings": settingsRoute.preload,
  "/settings": userSettingsRoute.preload,
};

/** Warm a lazy route's JS chunk ahead of click so Suspense rarely falls back. */
export function preloadRoute(path: string): void {
  const pathname = path.split(/[?#]/, 1)[0];
  const preload = ROUTE_PRELOADERS[pathname];
  if (!preload) return;
  void preload().catch(() => {});
}
