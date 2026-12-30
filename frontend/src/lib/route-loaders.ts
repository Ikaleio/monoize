import { createElement, lazy, type ComponentType } from "react";
import * as features from "@/features";

interface PreloadableRoute<P extends object> {
  Component: ComponentType<P>;
  preload: () => Promise<{ default: ComponentType<P> }>;
}

/**
 * Wrap a dynamic page import so preloading resolves the module ahead of render
 * and subsequent navigation renders synchronously without flashing Suspense.
 *
 * `loader` is false for a page that this build does not have. No route renders it then.
 */
function createPreloadable<P extends object>(
  loader: false | (() => Promise<{ default: ComponentType<P> }>),
): PreloadableRoute<P> {
  if (!loader)
    return { Component: () => null, preload: () => Promise.reject() };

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
const loginRoute = createPreloadable(
  features.accounts &&
    (async () => ({
      default: (await import("@/pages/login")).LoginPage,
    })),
);
const resetPasswordRoute = createPreloadable(
  features.accounts && (() => import("@/pages/reset-password")),
);
const adminDashboardRoute = createPreloadable(
  features.usage &&
    (async () => ({
      default: (await import("@/pages/admin-dashboard")).AdminDashboardPage,
    })),
);
const providersRoute = createPreloadable(async () => ({
  default: (await import("@/pages/providers")).ProvidersPage,
}));
const apiKeysRoute = createPreloadable(
  features.apiKeys &&
    (async () => ({
      default: (await import("@/pages/api-keys")).ApiKeysPage,
    })),
);
const announcementsRoute = createPreloadable(
  features.announcements && (() => import("@/pages/announcements")),
);
const usersRoute = createPreloadable(
  features.accounts &&
    (async () => ({
      default: (await import("@/pages/users")).UsersPage,
    })),
);
const codesRoute = createPreloadable(
  features.accounts && features.billing && (() => import("@/pages/codes")),
);
const groupsRoute = createPreloadable(
  features.groups &&
    (async () => ({
      default: (await import("@/pages/groups")).GroupsPage,
    })),
);
const billingPlansRoute = createPreloadable(
  features.billing &&
    (async () => ({
      default: (await import("@/pages/billing-plans")).BillingPlansPage,
    })),
);
const profilesRoute = createPreloadable(
  features.profiles &&
    (async () => ({
      default: (await import("@/pages/profiles")).ProfilesPage,
    })),
);
const clientsRoute = createPreloadable(
  features.clients &&
    (async () => ({
      default: (await import("@/pages/clients")).ClientsPage,
    })),
);
const settingsRoute = createPreloadable(async () => ({
  default: (await import("@/pages/settings")).SettingsPage,
}));
const userSettingsRoute = createPreloadable(
  features.accounts &&
    (async () => ({
      default: (await import("@/pages/user-settings")).UserSettingsPage,
    })),
);
const playgroundRoute = createPreloadable(
  features.playground &&
    (async () => ({
      default: (await import("@/pages/playground")).PlaygroundPage,
    })),
);
const requestLogsRoute = createPreloadable(async () => ({
  default: (await import("@/pages/request-logs")).RequestLogsPage,
}));
const requestCaptureRoute = createPreloadable(
  features.capture &&
    (async () => ({
      default: (await import("@/pages/request-capture")).RequestCapturePage,
    })),
);
const modelPricingRoute = createPreloadable(
  features.prices &&
    (async () => ({
      default: (await import("@/pages/model-pricing")).ModelPricingPage,
    })),
);
const capabilitiesRoute = createPreloadable(
  features.capabilityRules &&
    (async () => ({
      default: (await import("@/pages/capabilities")).CapabilitiesPage,
    })),
);
const modelMarketplaceRoute = createPreloadable(
  features.marketplace &&
    (async () => ({
      default: (await import("@/pages/model-marketplace")).ModelMarketplacePage,
    })),
);
const customTransformsRoute = createPreloadable(
  features.customTransforms &&
    (async () => ({
      default: (await import("@/pages/custom-transforms")).CustomTransformsPage,
    })),
);
const walletRoute = createPreloadable(
  features.billing &&
    (async () => ({
      default: (await import("@/pages/wallet")).WalletPage,
    })),
);
const paymentsRoute = createPreloadable(
  features.billing &&
    (async () => ({
      default: (await import("@/pages/payments")).PaymentsPage,
    })),
);
const notFoundRoute = createPreloadable(async () => ({
  default: (await import("@/pages/not-found")).NotFoundPage,
}));

export const LoginPage = loginRoute.Component;
export const ResetPasswordPage = resetPasswordRoute.Component;
export const AdminDashboardPage = adminDashboardRoute.Component;
export const ProvidersPage = providersRoute.Component;
export const ApiKeysPage = apiKeysRoute.Component;
export const AnnouncementsPage = announcementsRoute.Component;
export const UsersPage = usersRoute.Component;
export const CodesPage = codesRoute.Component;
export const GroupsPage = groupsRoute.Component;
export const BillingPlansPage = billingPlansRoute.Component;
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
export const ProfilesPage = profilesRoute.Component;
export const ClientsPage = clientsRoute.Component;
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
  "/dashboard/profiles": profilesRoute.preload,
  "/dashboard/clients": clientsRoute.preload,
  "/dashboard/groups": groupsRoute.preload,
  "/dashboard/custom-transforms": customTransformsRoute.preload,
  "/dashboard/models": modelPricingRoute.preload,
  "/dashboard/capabilities": capabilitiesRoute.preload,
  "/dashboard/plans": billingPlansRoute.preload,
  "/dashboard/payments": paymentsRoute.preload,
  "/dashboard/users": usersRoute.preload,
  "/dashboard/codes": codesRoute.preload,
  "/dashboard/admin-announcements": announcementsRoute.preload,
  "/dashboard/admin-settings": settingsRoute.preload,
  "/settings": userSettingsRoute.preload,
};

const CAPTURE_PATH = /^\/dashboard\/logs\/[^/]+\/capture$/;

/** Warm a lazy route's JS chunk ahead of click so Suspense rarely falls back. */
export function preloadRoute(path: string): void {
  const pathname = path.split(/[?#]/, 1)[0];
  const preload =
    features.capture && CAPTURE_PATH.test(pathname)
      ? requestCaptureRoute.preload
      : ROUTE_PRELOADERS[pathname];
  if (!preload) return;
  void preload().catch(() => {});
}
