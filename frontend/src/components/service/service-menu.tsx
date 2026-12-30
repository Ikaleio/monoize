import {
  Check,
  ChevronsUpDown,
  Copy,
  Download,
  FileText,
  Layers,
  Loader2,
  Network,
  Plus,
  RotateCw,
  Server,
  Settings,
  type LucideIcon,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { LanguageMenuRow, ThemeMenuRow } from "@/components/preference-menus";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { StatusDot } from "@/components/ui/status";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { useCopyToClipboard } from "@/hooks/use-copy-to-clipboard";
import { SUPPORTED_LANGUAGES } from "@/i18n";
import {
  useProfiles,
  useService,
  type Profile,
  type Service,
} from "@/lib/service";
import { useShell, type Preferences } from "@/lib/shell";
import { cn } from "@/lib/utils";
import { DesktopUpdate } from "./desktop-update";
import {
  openFileAction,
  restartAction,
  useServiceState,
  type ServiceAction,
  type ServiceState,
} from "./service-state";
import { usePreferences } from "./use-preferences";
import { useProfileSwitch } from "./use-profile-switch";

const ACTION_ICONS: Record<ServiceAction["kind"], LucideIcon> = {
  install: Download,
  add: Plus,
  show: Server,
  open_file: FileText,
  address: Network,
  restart: RotateCw,
};

/** Stands for all providers among the names of the profiles. */
const ALL = "";

/** The state as a dot, or as a wheel while it is changing. */
function StateMark({ state: { variant, busy } }: { state: ServiceState }) {
  return (
    <span className="flex size-4 shrink-0 items-center justify-center">
      {busy ? (
        <Loader2
          className="size-4 animate-spin text-muted-foreground"
          aria-hidden="true"
        />
      ) : (
        <StatusDot
          variant={variant === "neutral" ? "info" : variant}
          className={cn(
            variant === "neutral" && "bg-muted-foreground/60",
            // The dark destructive color is made for button fills and is too dim for a dot.
            variant === "destructive" && "dark:bg-error-foreground",
          )}
        />
      )}
    </span>
  );
}

function ActionItem({
  action,
  className,
  onNavigate,
}: {
  action: ServiceAction;
  className?: string;
  onNavigate: () => void;
}) {
  const navigate = useNavigate();
  const Icon = action.busy ? Loader2 : ACTION_ICONS[action.kind];
  return (
    <DropdownMenuItem
      className={className}
      disabled={action.busy}
      onSelect={(event) => {
        if ("to" in action) {
          onNavigate();
          void navigate(action.to, { state: action.state });
          return;
        }
        // The menu stays to show how it goes. A file opens in another window.
        if (action.kind !== "open_file") event.preventDefault();
        action.run();
      }}
    >
      <Icon className={cn(action.busy && "animate-spin")} aria-hidden="true" />
      {action.label}
    </DropdownMenuItem>
  );
}

function AddressItem({ url }: { url: string }) {
  const { t } = useTranslation();
  const { copied, copy } = useCopyToClipboard();
  const Icon = copied ? Check : Copy;
  return (
    <DropdownMenuItem
      aria-label={t("service.copyAddress", { address: url })}
      onSelect={(event) => {
        event.preventDefault();
        void copy(url);
      }}
    >
      <span className="min-w-0 flex-1 truncate font-mono text-xs">{url}</span>
      <Icon className="text-muted-foreground" aria-hidden="true" />
      <span role="status" className="sr-only">
        {copied && t("common.copied")}
      </span>
    </DropdownMenuItem>
  );
}

function ProfileItems({
  profiles,
  active,
  disabled,
  onManage,
}: {
  profiles: Profile[];
  active: string | null;
  disabled?: boolean;
  onManage: () => void;
}) {
  const { t } = useTranslation();
  const { switching, switchTo } = useProfileSwitch();
  return (
    <DropdownMenuGroup>
      <DropdownMenuLabel className="font-normal text-muted-foreground">
        {t("nav.profiles")}
      </DropdownMenuLabel>
      <DropdownMenuRadioGroup
        aria-label={t("nav.profiles")}
        className="max-h-40 overflow-y-auto"
        value={active ?? ALL}
        onValueChange={(name) => {
          if (name !== (active ?? ALL)) void switchTo(name || null);
        }}
      >
        {[ALL, ...profiles.map(({ name }) => name)].map((name) => (
          <DropdownMenuRadioItem
            key={name}
            value={name}
            disabled={disabled || switching !== undefined}
            onSelect={(event) => event.preventDefault()}
          >
            <span
              className={cn("min-w-0 flex-1 truncate", name && "font-typed")}
            >
              {name || t("profiles.all")}
            </span>
            {switching === (name || null) && (
              <Loader2 className="size-4 animate-spin" aria-hidden="true" />
            )}
          </DropdownMenuRadioItem>
        ))}
      </DropdownMenuRadioGroup>
      <DropdownMenuItem onSelect={onManage}>
        <Layers aria-hidden="true" />
        {t("profiles.manage")}
      </DropdownMenuItem>
    </DropdownMenuGroup>
  );
}

function PreferenceItems() {
  const { t } = useTranslation();
  const { preferences, save } = usePreferences();
  const names = new Map<string, string>([
    ["system", t("settings.systemLanguage")],
    ...SUPPORTED_LANGUAGES.map(
      (code) => [code, t(`language.${code}`)] as const,
    ),
  ]);
  return (
    <>
      <ThemeMenuRow
        value={preferences.theme}
        onChange={(theme) => void save({ theme })}
      />
      <DropdownMenuSeparator />
      <LanguageMenuRow
        inline={false}
        current={names.get(preferences.language) ?? ""}
      >
        <DropdownMenuRadioGroup
          value={preferences.language}
          onValueChange={(language) =>
            void save({ language: language as Preferences["language"] })
          }
        >
          {[...names].map(([code, name]) => (
            <DropdownMenuRadioItem key={code} value={code}>
              {name}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </LanguageMenuRow>
    </>
  );
}

/** False while a restart would only drop the settings that still work. */
const canRestart = ({ health: { status } }: Service) =>
  status !== "invalid_config" && status !== "missing_variable";

function MenuItems({
  state,
  onNavigate,
}: {
  state: ServiceState;
  onNavigate: () => void;
}) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const online = useShell().service === "online";
  const { data } = useService();
  const { data: profiles } = useProfiles();
  // What Lite said last does not hold while it is away.
  const service = online ? data : undefined;
  const { action } = state;
  // The state says so already, and the item that started it shows the rest.
  const restarting = action?.kind === "restart" && action.busy;
  const open = (to: string) => {
    onNavigate();
    void navigate(to);
  };
  return (
    <>
      <div className="px-2 py-1.5">
        <p className="flex items-center gap-2 text-sm font-medium">
          <StateMark state={state} />
          {state.label}
        </p>
        <p className="mt-1 text-xs leading-5 text-muted-foreground [overflow-wrap:anywhere]">
          {state.reason}
        </p>
      </div>
      {action && !restarting && (
        <ActionItem
          action={action}
          className="font-medium text-primary focus:text-primary"
          onNavigate={onNavigate}
        />
      )}
      {service?.serving && <AddressItem url={service.serving} />}
      {service && profiles && profiles.length > 0 && (
        <>
          <DropdownMenuSeparator />
          <ProfileItems
            profiles={profiles}
            active={service.active_profile}
            disabled={restarting}
            onManage={() => open("/dashboard/profiles")}
          />
        </>
      )}
      <DropdownMenuSeparator />
      <PreferenceItems />
      <DropdownMenuSeparator />
      <DropdownMenuGroup>
        <DesktopUpdate />
        <DropdownMenuItem onSelect={() => open("/dashboard/admin-settings")}>
          <Settings aria-hidden="true" />
          {t("nav.systemSettings")}
        </DropdownMenuItem>
        {/* An action that solves the state is at the top already. */}
        {action?.kind !== "open_file" && (
          <ActionItem action={openFileAction(t)} onNavigate={onNavigate} />
        )}
        {service &&
          canRestart(service) &&
          (restarting || action?.kind !== "restart") && (
            <ActionItem
              action={restartAction(t, restarting)}
              onNavigate={onNavigate}
            />
          )}
      </DropdownMenuGroup>
      {service && (
        <p className="px-2 py-1.5 text-xs text-muted-foreground">
          Monoize Lite {service.version}
        </p>
      )}
    </>
  );
}

/** The state of the service in the place of the user menu, and what can be done about it. */
export function ServiceMenu({
  collapsed,
  onNavigate,
}: {
  collapsed: boolean;
  onNavigate: () => void;
}) {
  const state = useServiceState();
  const online = useShell().service === "online";
  const { data: service } = useService();
  if (!state || !service) return null;
  const { label, variant } = state;
  const profile = online ? service.active_profile : null;
  const address =
    online && service.serving ? new URL(service.serving).host : null;
  // A problem needs the room of the first line, and the profile does not explain it.
  const beside = variant === "success" ? profile : null;
  const below = address ?? profile;
  return (
    <DropdownMenu>
      <Tooltip>
        <TooltipTrigger asChild>
          <DropdownMenuTrigger asChild>
            <Button
              variant="ghost"
              size="sm"
              aria-label={
                collapsed
                  ? [label, beside, below].filter(Boolean).join(", ")
                  : undefined
              }
              className={cn(
                "group w-full",
                collapsed
                  ? "justify-center px-2"
                  : "h-auto min-h-10 justify-start gap-3 px-2.5 py-1",
              )}
            >
              <StateMark state={state} />
              {!collapsed && (
                <>
                  <span className="flex min-w-0 flex-1 flex-col items-start leading-tight">
                    <span className="flex max-w-full items-baseline gap-1.5 text-sm">
                      <span className="shrink-0 font-medium">{label}</span>
                      {beside && (
                        <span
                          title={beside}
                          className="min-w-0 truncate font-typed font-normal text-muted-foreground"
                        >
                          {beside}
                        </span>
                      )}
                    </span>
                    {below && (
                      <span
                        title={below}
                        className={cn(
                          "max-w-full truncate text-xs font-normal text-muted-foreground",
                          address ? "font-mono" : "font-typed",
                        )}
                      >
                        {below}
                      </span>
                    )}
                  </span>
                  <ChevronsUpDown
                    className="text-muted-foreground"
                    aria-hidden="true"
                  />
                </>
              )}
            </Button>
          </DropdownMenuTrigger>
        </TooltipTrigger>
        {collapsed && (
          <TooltipContent side="right" sideOffset={8}>
            <div className="space-y-0.5">
              <p className="font-medium">{label}</p>
              {[beside, below].map(
                (line) =>
                  line && (
                    <p key={line} className="text-xs text-muted-foreground">
                      {line}
                    </p>
                  ),
              )}
            </div>
          </TooltipContent>
        )}
      </Tooltip>
      <span role="status" className="sr-only">
        {label}
      </span>
      <DropdownMenuContent
        align={collapsed ? "end" : "start"}
        side={collapsed ? "right" : "top"}
        className="w-72"
      >
        <MenuItems state={state} onNavigate={onNavigate} />
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
