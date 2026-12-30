import { useState } from "react";
import { Navigate, Outlet, Link, useLocation } from "react-router-dom";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import {
  LayoutDashboard,
  Bell,
  Megaphone,
  Users,
  Key,
  Settings,
  Server,
  Menu,
  MessageSquareCode,
  ScrollText,
  Database,
  Store,
  CalendarClock,
  Gauge,
  Boxes,
  Code2,
  Cpu,
  PanelLeftClose,
  PanelLeftOpen,
  Wallet,
  CreditCard,
  AlertTriangle,
  Layers,
  Plug,
} from "lucide-react";
import * as features from "@/features";
import { useAuth } from "@/hooks/use-auth";
import { Button } from "@/components/ui/button";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarProvider,
  SidebarSeparator,
  SidebarTrigger,
  useSidebar,
} from "@/components/ui/sidebar";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { motion } from "framer-motion";
import { cn } from "@/lib/utils";
import { MonoizeLogo } from "@/components/MonoizeLogo";
import { ServiceMenu } from "@/components/service/service-menu";
import { ServiceNotice } from "@/components/service/service-notice";
import { UserCenterMenu } from "@/components/user-center-menu";
import { springs } from "@/components/ui/motion";
import {
  DashboardScrollParentContext,
  MobileHeaderContext,
} from "@/lib/dashboard-scroll";
import { useMediaQuery } from "@/hooks/use-media-query";
import { formatDateTime } from "@/lib/format-time";
import { preloadRoute } from "@/lib/route-loaders";
import { usePersonalUsage } from "@/lib/swr";
import { readStoredUsageWindow } from "@/lib/usage-window";
import { build } from "@/lib/version";

interface NavItem {
  to: string;
  icon: React.ComponentType<{ className?: string }>;
  label: string;
  exact?: boolean;
}

/** Leaves out the pages of features that this build does not have. */
const navLinks = (items: (NavItem | false)[]) =>
  items.filter((item) => item !== false);

const navTransition = springs.snappy;

// Share the route's SWR key, including the authenticated user. Leaving the
// link unmounts this subscriber instead of polling a page nobody is viewing.
function PrepareHome() {
  const { user } = useAuth();
  const [range] = useState(readStoredUsageWindow);
  usePersonalUsage(user?.id, range);
  return null;
}

function NavLink({ to, icon: Icon, label, exact = false }: NavItem) {
  const location = useLocation();
  const { isMobile, state, setOpenMobile } = useSidebar();
  const isActive = exact
    ? location.pathname === to
    : location.pathname === to || location.pathname.startsWith(to + "/");
  const [intent, setIntent] = useState(false);
  const prepare = features.usage && !isActive && to === "/dashboard";
  const onNavIntent = () => {
    preloadRoute(to);
    if (prepare) setIntent(true);
  };
  const onNavLeave = prepare ? () => setIntent(false) : undefined;

  return (
    <SidebarMenuItem>
      <SidebarMenuButton
        asChild
        isActive={isActive}
        tooltip={label}
        className={cn(
          "relative data-[active=true]:text-primary",
          isMobile && "data-[active=true]:bg-primary/10",
        )}
      >
        <Link
          to={to}
          onPointerEnter={isActive ? undefined : onNavIntent}
          onPointerLeave={onNavLeave}
          onFocus={isActive ? undefined : onNavIntent}
          onBlur={onNavLeave}
          onClick={() => {
            setIntent(false);
            setOpenMobile(false);
          }}
          aria-current={isActive ? "page" : undefined}
          aria-label={label}
        >
          {isActive && !isMobile && (
            <motion.div
              layoutId={`nav-active-${state}`}
              className="absolute inset-0 rounded-md bg-primary/10"
              transition={navTransition}
            />
          )}
          <Icon className="relative" />
          <span className="relative">{label}</span>
        </Link>
      </SidebarMenuButton>
      {prepare && intent && <PrepareHome />}
    </SidebarMenuItem>
  );
}

function VersionLink() {
  const { t, i18n } = useTranslation();
  const { user } = useAuth();
  // The server names a newer version only to administrators.
  const update = features.accounts ? user?.available_update : undefined;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <a
          href={
            update
              ? `https://monoize.dev/${i18n.resolvedLanguage ?? "en"}/docs/upgrade`
              : "https://github.com/Ikaleio/monoize"
          }
          target="_blank"
          rel="noreferrer"
          className={cn(
            "mt-0.5 self-start text-xs tabular-nums underline-offset-2 hover:underline",
            update ? "text-primary" : "text-muted-foreground",
          )}
        >
          {update ? `${build.version} → ${update}` : build.version}
        </a>
      </TooltipTrigger>
      <TooltipContent side="bottom" align="start">
        {update && <p>{t("runtime.newVersion", { version: update })}</p>}
        {build.commit && <p className="font-mono">{build.commit}</p>}
        <p>{t("runtime.builtAt", { time: formatDateTime(build.time) })}</p>
      </TooltipContent>
    </Tooltip>
  );
}

function SidebarBrandHeader({
  collapsed,
  isMobile,
  toggleSidebar,
}: {
  collapsed: boolean;
  isMobile: boolean;
  toggleSidebar: () => void;
}) {
  const { t } = useTranslation();
  if (collapsed) {
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="group size-10 p-1"
            aria-label={t("nav.expandSidebar")}
            aria-expanded={false}
            onClick={toggleSidebar}
          >
            <span className="relative flex size-8 items-center justify-center text-foreground">
              <MonoizeLogo className="absolute inset-0 !size-full transition-opacity duration-150 group-hover:opacity-0 group-focus-visible:opacity-0" />
              <PanelLeftOpen
                data-icon="inline-start"
                className="opacity-0 transition-opacity duration-150 group-hover:opacity-100 group-focus-visible:opacity-100"
              />
            </span>
          </Button>
        </TooltipTrigger>
        <TooltipContent side="right" sideOffset={8}>
          {t("nav.expandSidebar")}
        </TooltipContent>
      </Tooltip>
    );
  }
  return (
    <div className="flex items-center gap-2">
      <div className="flex min-w-0 flex-1 items-center gap-3 px-2.5 py-2.5">
        <MonoizeLogo className="size-8 shrink-0 text-foreground" />
        <div className="flex min-w-0 flex-col leading-none">
          <span className="truncate font-display text-lg font-semibold leading-5 tracking-tight">
            Monoize
          </span>
          <VersionLink />
        </div>
      </div>
      {!isMobile && (
        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="shrink-0"
              aria-label={t("nav.collapseSidebar")}
              aria-expanded={true}
              onClick={toggleSidebar}
            >
              <PanelLeftClose data-icon="inline-start" />
            </Button>
          </TooltipTrigger>
          <TooltipContent side="right" sideOffset={8}>
            {t("nav.collapseSidebar")}
          </TooltipContent>
        </Tooltip>
      )}
    </div>
  );
}

function navigation(t: TFunction) {
  // One user needs no division into own and admin pages, so keys and log join the other list.
  const keys = features.apiKeys && {
    to: "/dashboard/tokens",
    icon: Key,
    label: t("nav.apiKeys"),
  };
  const logs = {
    to: "/dashboard/logs",
    icon: ScrollText,
    label: t("nav.logs"),
  };
  const navItems = navLinks([
    features.usage && {
      to: "/dashboard",
      icon: LayoutDashboard,
      label: t("nav.dashboard"),
      exact: true,
    },
    features.accounts && keys,
    features.billing && {
      to: "/dashboard/wallet",
      icon: Wallet,
      label: t("nav.wallet"),
    },
    features.accounts && logs,
    features.playground && {
      to: "/dashboard/playground",
      icon: MessageSquareCode,
      label: t("nav.playground"),
    },
    features.marketplace && {
      to: "/dashboard/marketplace",
      icon: Store,
      label: t("nav.marketplace"),
    },
    features.announcements && {
      to: "/dashboard/announcements",
      icon: Bell,
      label: t("nav.announcements"),
    },
  ]);

  const adminNavItems = navLinks([
    features.usage && {
      to: "/dashboard/admin",
      icon: Gauge,
      label: t("nav.adminDashboard"),
    },
    { to: "/dashboard/providers", icon: Server, label: t("nav.providers") },
    features.profiles && {
      to: "/dashboard/profiles",
      icon: Layers,
      label: t("nav.profiles"),
    },
    !features.accounts && keys,
    !features.accounts && logs,
    features.clients && {
      to: "/dashboard/clients",
      icon: Plug,
      label: t("nav.clients"),
    },
    features.prices && {
      to: "/dashboard/models",
      icon: Database,
      label: t("nav.models"),
    },
    features.capabilityRules && {
      to: "/dashboard/capabilities",
      icon: Cpu,
      label: t("nav.capabilities"),
    },
    features.billing && {
      to: "/dashboard/plans",
      icon: CalendarClock,
      label: t("nav.billingPlans"),
    },
    features.billing && {
      to: "/dashboard/payments",
      icon: CreditCard,
      label: t("nav.payments"),
    },
    features.accounts && {
      to: "/dashboard/users",
      icon: Users,
      label: t("nav.users"),
    },
    features.groups && {
      to: "/dashboard/groups",
      icon: Boxes,
      label: t("nav.groups"),
    },
    features.announcements && {
      to: "/dashboard/admin-announcements",
      icon: Megaphone,
      label: t("nav.manageAnnouncements"),
    },
    features.customTransforms && {
      to: "/dashboard/custom-transforms",
      icon: Code2,
      label: t("nav.customTransforms"),
    },
    {
      to: "/dashboard/admin-settings",
      icon: Settings,
      label: t("nav.systemSettings"),
    },
  ]);
  return { navItems, adminNavItems };
}

function AppSidebar() {
  const { user } = useAuth();
  const { t } = useTranslation();
  const { isMobile, state, setOpenMobile, toggleSidebar } = useSidebar();
  const collapsed = !isMobile && state === "collapsed";
  const onNavigate = () => setOpenMobile(false);
  const isAdmin = user?.role === "super_admin" || user?.role === "admin";
  const { navItems, adminNavItems } = navigation(t);

  return (
    <Sidebar variant="sidebar" collapsible="icon">
      <SidebarHeader className="p-3 group-data-[collapsible=icon]:items-center">
        <SidebarBrandHeader
          collapsed={collapsed}
          isMobile={isMobile}
          toggleSidebar={toggleSidebar}
        />
      </SidebarHeader>
      <SidebarSeparator className="mx-3" />
      <SidebarContent>
        <nav aria-label={t("nav.sidebarTitle")}>
          {features.accounts && (
            <SidebarGroup className="p-3 group-data-[collapsible=icon]:px-4">
              <SidebarGroupContent>
                <SidebarMenu>
                  {navItems.map((item) => (
                    <NavLink key={item.to} {...item} />
                  ))}
                </SidebarMenu>
              </SidebarGroupContent>
            </SidebarGroup>
          )}
          {isAdmin && (
            <>
              {features.accounts && <SidebarSeparator className="mx-3" />}
              <SidebarGroup className="p-3 group-data-[collapsible=icon]:px-4">
                {features.accounts && (
                  <SidebarGroupLabel>{t("nav.admin")}</SidebarGroupLabel>
                )}
                <SidebarGroupContent>
                  <SidebarMenu>
                    {adminNavItems.map((item) => (
                      <NavLink key={item.to} {...item} />
                    ))}
                  </SidebarMenu>
                </SidebarGroupContent>
              </SidebarGroup>
            </>
          )}
        </nav>
      </SidebarContent>
      <SidebarFooter className="gap-3 p-3">
        <SidebarSeparator className="mx-0" />
        {features.accounts ? (
          <UserCenterMenu collapsed={collapsed} onNavigate={onNavigate} />
        ) : (
          <ServiceMenu collapsed={collapsed} onNavigate={onNavigate} />
        )}
      </SidebarFooter>
    </Sidebar>
  );
}

const SIDEBAR_STORAGE_KEY = "monoize-sidebar";

export function DashboardLayout() {
  const { user, loading } = useAuth();
  const { t } = useTranslation();
  const location = useLocation();
  const [mainPane, setMainPane] = useState<HTMLElement | null>(null);
  const [mobileHeader, setMobileHeader] = useState<HTMLDivElement | null>(null);
  const compact = useMediaQuery("(max-width: 767px)");
  // Desktop collapse state survives reloads (DL1f); the mobile sheet is independent.
  const [sidebarOpen, setSidebarOpen] = useState(
    () => localStorage.getItem(SIDEBAR_STORAGE_KEY) !== "collapsed",
  );
  const changeSidebarOpen = (open: boolean) => {
    setSidebarOpen(open);
    localStorage.setItem(SIDEBAR_STORAGE_KEY, open ? "expanded" : "collapsed");
  };

  if (loading) {
    return (
      <div className="flex min-h-dvh items-center justify-center bg-background">
        <motion.div
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          className="text-muted-foreground"
        >
          {t("common.loading")}
        </motion.div>
      </div>
    );
  }

  if (!user) {
    return <Navigate to="/login" replace state={{ from: location }} />;
  }

  const admin = user.role === "super_admin" || user.role === "admin";
  const showBareStartupWarning = admin && user.legacy_bare_startup === true;

  return (
    <SidebarProvider
      open={sidebarOpen}
      onOpenChange={changeSidebarOpen}
      className="h-dvh overflow-hidden bg-background"
    >
      <AppSidebar />
      <SidebarTrigger
        variant="outline"
        className="fixed left-4 top-4 z-10 size-11 lg:hidden"
        aria-label={t("nav.openSidebar")}
      >
        <Menu aria-hidden="true" />
      </SidebarTrigger>
      {compact && (
        <div
          ref={setMobileHeader}
          className="fixed left-[4.5rem] right-3 top-4 z-10"
        />
      )}

      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden py-6 pt-16 lg:pt-6">
        {features.accounts && showBareStartupWarning && (
          <div className="mb-4 px-3 md:px-6 lg:px-8">
            <div
              role="alert"
              className="mx-auto flex w-full max-w-6xl items-start gap-3 rounded-lg border border-warning/40 bg-warning/10 px-4 py-3 text-sm text-foreground"
            >
              <AlertTriangle
                className="mt-0.5 size-4 shrink-0 text-warning"
                aria-hidden="true"
              />
              <div className="min-w-0 flex-1 leading-relaxed">
                <span className="font-semibold">
                  {t("runtime.legacyBareStartupTitle")}
                </span>{" "}
                <span className="text-muted-foreground">
                  {t("runtime.legacyBareStartupPrefix")}
                </span>
                <code className="mx-1 rounded bg-background/80 px-1.5 py-0.5 font-mono text-xs font-medium text-foreground ring-1 ring-border">
                  monoize serve
                </code>
                <span className="text-muted-foreground">
                  {t("runtime.legacyBareStartupSuffix")}
                </span>
              </div>
            </div>
          </div>
        )}
        {features.shell && <ServiceNotice />}
        {/* The pane spans the full width so its scrollbar sits at the viewport edge (DL7c).
            Its gutter is always reserved, so short and long pages lay out at the same width. */}
        <main
          ref={setMainPane}
          className="flex min-h-0 min-w-0 w-full flex-1 flex-col overflow-y-auto scrollbar-gutter-stable px-3 pt-1 md:px-6 md:pt-0 lg:px-8"
        >
          <div className="mx-auto flex w-full min-w-0 max-w-6xl flex-1 flex-col">
            <DashboardScrollParentContext.Provider value={mainPane}>
              <MobileHeaderContext.Provider value={mobileHeader}>
                <Outlet />
              </MobileHeaderContext.Provider>
            </DashboardScrollParentContext.Provider>
          </div>
        </main>
      </div>
    </SidebarProvider>
  );
}
