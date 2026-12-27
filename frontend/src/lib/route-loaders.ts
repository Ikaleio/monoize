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

// Named exports load through `async`: inferring `P` through `.then` yields
// `ComponentType<never>`.
const loginRoute = createPreloadable(async () => ({
  default: (await import("@/pages/login")).LoginPage,
}));
const adminDashboardRoute = createPreloadable(async () => ({
  default: (await import("@/pages/admin-dashboard")).AdminDashboardPage,
}));
const providersRoute = createPreloadable(async () => ({
  default: (await import("@/pages/providers")).ProvidersPage,
}));
const apiKeysRoute = createPreloadable(async () => ({
  default: (await import("@/pages/api-keys")).ApiKeysPage,
}));
const announcementsRoute = createPreloadable(
  () => import("@/pages/announcements"),
);
const usersRoute = createPreloadable(async () => ({
  default: (await import("@/pages/users")).UsersPage,
}));
const groupsRoute = createPreloadable(async () => ({
  default: (await import("@/pages/groups")).GroupsPage,
}));
const billingPlansRoute = createPreloadable(async () => ({
  default: (await import("@/pages/billing-plans")).BillingPlansPage,
}));
const runtimeSettingsRoute = createPreloadable(
  () => import("@/pages/runtime-settings"),
);
const settingsRoute = createPreloadable(async () => ({
  default: (await import("@/pages/settings")).SettingsPage,
}));
const userSettingsRoute = createPreloadable(async () => ({
  default: (await import("@/pages/user-settings")).UserSettingsPage,
}));
const playgroundRoute = createPreloadable(async () => ({
  default: (await import("@/pages/playground")).PlaygroundPage,
}));
const requestLogsRoute = createPreloadable(async () => ({
  default: (await import("@/pages/request-logs")).RequestLogsPage,
}));
const requestCaptureRoute = createPreloadable(async () => ({
  default: (await import("@/pages/request-capture")).RequestCapturePage,
}));
const modelPricingRoute = createPreloadable(async () => ({
  default: (await import("@/pages/model-pricing")).ModelPricingPage,
}));
const capabilitiesRoute = createPreloadable(async () => ({
  default: (await import("@/pages/capabilities")).CapabilitiesPage,
}));
const modelMarketplaceRoute = createPreloadable(async () => ({
  default: (await import("@/pages/model-marketplace")).ModelMarketplacePage,
}));
const customTransformsRoute = createPreloadable(async () => ({
  default: (await import("@/pages/custom-transforms")).CustomTransformsPage,
}));
const walletRoute = createPreloadable(async () => ({
  default: (await import("@/pages/wallet")).WalletPage,
}));
const paymentsRoute = createPreloadable(async () => ({
  default: (await import("@/pages/payments")).PaymentsPage,
}));
const notFoundRoute = createPreloadable(async () => ({
  default: (await import("@/pages/not-found")).NotFoundPage,
}));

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
export const RequestCapturePage = requestCaptureRoute.Component;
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

const CAPTURE_PATH = /^\/dashboard\/logs\/[^/]+\/capture$/;

/** Warm a lazy route's JS chunk ahead of click so Suspense rarely falls back. */
export function preloadRoute(path: string): void {
  const pathname = path.split(/[?#]/, 1)[0];
  const preload = CAPTURE_PATH.test(pathname)
    ? requestCaptureRoute.preload
    : ROUTE_PRELOADERS[pathname];
  if (!preload) return;
  void preload().catch(() => {});
}
