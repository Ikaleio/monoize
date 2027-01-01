/* eslint-disable react-refresh/only-export-components */
import { Suspense, useEffect, type ReactNode } from "react";
import {
  createBrowserRouter,
  Navigate,
  Outlet,
  useMatches,
  type RouteObject,
  type UIMatch,
} from "react-router-dom";
import { SWRConfig } from "swr";
import { MotionConfig } from "framer-motion";
import { useTranslation } from "react-i18next";
import * as features from "@/features";
import { AuthProvider, useAuth } from "@/hooks/use-auth";
import { ThemeProvider } from "@/hooks/use-theme";
import { Toaster } from "@/components/ui/sonner";
import { CopyProvider } from "@/components/ui/copy-provider";
import { RouteErrorBoundary } from "@/components/ui/error-boundary";
import { PageWrapper } from "@/components/ui/motion";
import { ShellGate } from "@/components/service/shell-gate";
import { NoPermissionState } from "@/components/ui/no-permission";
import { RouteSkeleton, type RouteSkeletonKind } from "@/components/ui/route-skeleton";
import {
  AdminDashboardPage,
  AnnouncementsPage,
  ApiKeysPage,
  BillingPlansPage,
  CapabilitiesPage,
  ClientsPage,
  CodesPage,
  CustomTransformsPage,
  GroupsPage,
  LoginPage,
  ModelMarketplacePage,
  ModelPricingPage,
  NotFoundPage,
  PaymentsPage,
  PlaygroundPage,
  ProfilesPage,
  ProvidersPage,
  RequestCapturePage,
  RequestLogsPage,
  ResetPasswordPage,
  SettingsPage,
  UserSettingsPage,
  UsersPage,
  WalletPage,
} from "@/lib/route-loaders";
import { usePublicSettings } from "@/lib/swr";
import { DashboardLayout } from "@/pages/layout";
import { DashboardPage } from "@/pages/dashboard";
import { AnnouncementPrompt } from "@/components/announcement-prompt";
import "@/i18n";

/** Route `handle`: the i18n key of the page title, shared by the nav label and `document.title`. */
interface RouteHandle {
  titleKey: string;
}

const DEFAULT_SITE_NAME = "Monoize";

function routeTitleKey(matches: UIMatch[]): string | undefined {
  for (let index = matches.length - 1; index >= 0; index -= 1) {
    const handle = matches[index].handle as RouteHandle | undefined;
    if (handle?.titleKey) return handle.titleKey;
  }
  return undefined;
}

/** Keeps `document.title` at `{page title} · {site_name}` (dashboard-ui-layout.spec.md DL8). */
function DocumentTitle() {
  const { t } = useTranslation();
  const matches = useMatches();
  const { data: publicSettings } = usePublicSettings();
  const siteName = publicSettings?.site_name.trim() || DEFAULT_SITE_NAME;
  const titleKey = routeTitleKey(matches);
  const title = titleKey ? `${t(titleKey)} · ${siteName}` : siteName;

  useEffect(() => {
    document.title = title;
  }, [title]);

  return null;
}

function AppRoot() {
  return (
    <MotionConfig reducedMotion="user">
      <ThemeProvider>
        <SWRConfig
          value={{
            revalidateOnFocus: true,
            revalidateOnReconnect: true,
            dedupingInterval: 2000,
          }}
        >
          <AuthProvider>
            <DocumentTitle />
            <CopyProvider>
              {features.announcements && <AnnouncementPrompt />}
              {features.shell ? (
                <ShellGate>
                  <Outlet />
                </ShellGate>
              ) : (
                <Outlet />
              )}
            </CopyProvider>
          </AuthProvider>
        </SWRConfig>
        <Toaster />
      </ThemeProvider>
    </MotionConfig>
  );
}

/**
 * Admin-only routes (DL6a). Non-admins get the shared no-permission state; the page
 * component never mounts, so it never fetches.
 */
function RequireAdmin() {
  const { user } = useAuth();
  const { t } = useTranslation();
  const titleKey = routeTitleKey(useMatches());
  if (user?.role === "admin" || user?.role === "super_admin") {
    return <Outlet />;
  }
  return <NoPermissionState title={titleKey ? t(titleKey) : undefined} />;
}

interface PageOptions {
  skeleton?: RouteSkeletonKind;
  headerActions?: number;
  rows?: number;
  columns?: number;
  instant?: boolean;
}

// Key the outer PageWrapper (which wraps Suspense) per route so navigating to a
// downloading chunk shows the skeleton immediately and enters once without
// replaying the enter animation when the real page mounts.
const page = (
  titleKey: string,
  element: ReactNode,
  options: PageOptions = {},
) => {
  const {
    skeleton = "table",
    headerActions = 0,
    rows,
    columns,
    instant = false,
  } = options;
  const fallback = (
    <RouteSkeleton
      kind={skeleton}
      headerActions={headerActions}
      rows={rows}
      columns={columns}
    />
  );

  return {
    handle: { titleKey } satisfies RouteHandle,
    element:
      skeleton === "login" ? (
        <Suspense key={titleKey} fallback={fallback}>
          {element}
        </Suspense>
      ) : (
        <PageWrapper
          key={titleKey}
          instant={instant}
          className="flex min-h-0 min-w-0 flex-1 flex-col"
        >
          <Suspense fallback={fallback}>{element}</Suspense>
        </PageWrapper>
      ),
  };
};

/** Leaves out the pages of features that this build does not have. */
const routes = (entries: (RouteObject | false)[]) => entries.filter((entry) => entry !== false);

export const router = createBrowserRouter([
  {
    path: "/",
    element: <AppRoot />,
    errorElement: <RouteErrorBoundary />,
    children: routes([
      { index: true, element: <Navigate to="/dashboard" replace /> },
      features.accounts && { path: "login", ...page("auth.signIn", <LoginPage />, { skeleton: "login" }) },
      features.accounts && { path: "reset-password", ...page("mail.reset", <ResetPasswordPage />, { skeleton: "login" }) },
      {
        element: <DashboardLayout />,
        children: [
          {
            // Errors render inside the shell, so the sidebar stays usable (DL9).
            errorElement: <RouteErrorBoundary />,
            children: routes([
              {
                path: "dashboard",
                children: routes([
                  features.usage && { index: true, ...page("nav.dashboard", <DashboardPage />, { skeleton: "header", instant: true }) },
                  !features.usage && { index: true, element: <Navigate to="/dashboard/providers" replace /> },
                  features.apiKeys && { path: "tokens", ...page("nav.apiKeys", <ApiKeysPage />, { headerActions: 1 }) },
                  features.billing && { path: "wallet", ...page("nav.wallet", <WalletPage />, { skeleton: "header" }) },
                  { path: "logs", ...page("nav.logs", <RequestLogsPage />, { instant: true }) },
                  features.capture && {
                    path: "logs/:requestId/capture",
                    ...page("capture.title", <RequestCapturePage />, { skeleton: "header", headerActions: 1, instant: true }),
                  },
                  features.announcements && { path: "announcements", ...page("nav.announcements", <AnnouncementsPage />, { skeleton: "rows" }) },
                  features.playground && { path: "playground", ...page("nav.playground", <PlaygroundPage />, { skeleton: "none", instant: true }) },
                  features.marketplace && { path: "marketplace", ...page("nav.marketplace", <ModelMarketplacePage />, { rows: 6, columns: 6 }) },
                  {
                    element: <RequireAdmin />,
                    children: routes([
                      features.usage && {
                        path: "admin",
                        ...page("nav.adminDashboard", <AdminDashboardPage />, { skeleton: "header", headerActions: 1 }),
                      },
                      { path: "providers", ...page("nav.providers", <ProvidersPage />, { skeleton: "rows", headerActions: 1, instant: true }) },
                      features.profiles && { path: "profiles", ...page("nav.profiles", <ProfilesPage />, { headerActions: 1, rows: 4, columns: 3 }) },
                      features.clients && { path: "clients", ...page("nav.clients", <ClientsPage />, { rows: 2, columns: 4 }) },
                      features.groups && { path: "groups", ...page("nav.groups", <GroupsPage />, { headerActions: 1, rows: 5, columns: 5 }) },
                      features.customTransforms && {
                        path: "custom-transforms",
                        ...page("nav.customTransforms", <CustomTransformsPage />, { skeleton: "cards", headerActions: 2 }),
                      },
                      features.prices && { path: "models", ...page("nav.models", <ModelPricingPage />, { instant: true }) },
                      features.capabilityRules && { path: "capabilities", ...page("nav.capabilities", <CapabilitiesPage />, { instant: true }) },
                      features.billing && { path: "plans", ...page("nav.billingPlans", <BillingPlansPage />, { headerActions: 1, rows: 3, columns: 6 }) },
                      features.billing && { path: "payments", ...page("nav.payments", <PaymentsPage />) },
                      features.accounts && { path: "users", ...page("nav.users", <UsersPage />, { headerActions: 1 }) },
                      features.accounts && features.billing && { path: "codes", ...page("nav.codes", <CodesPage />, { headerActions: 1, columns: 7 }) },
                      features.announcements && {
                        path: "admin-announcements",
                        ...page("nav.manageAnnouncements", <AnnouncementsPage admin />, { skeleton: "rows", headerActions: 1 }),
                      },
                      features.serverSettings && {
                        path: "admin-settings/runtime",
                        // Bookmarks of the former separate page.
                        element: <Navigate to="/dashboard/admin-settings?category=server.resources" replace />,
                      },
                      {
                        path: "admin-settings",
                        ...page("nav.systemSettings", <SettingsPage />, { skeleton: "settings" }),
                      },
                    ]),
                  },
                ]),
              },
              features.accounts && { path: "settings", ...page("nav.accountSettings", <UserSettingsPage />, { skeleton: "header" }) },
              { path: "*", ...page("errors.notFoundTitle", <NotFoundPage />, { skeleton: "none" }) },
            ]),
          },
        ],
      },
    ]),
  },
]);
