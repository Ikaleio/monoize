import {
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type Dispatch,
  type SetStateAction,
} from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import {
  Link,
  useLocation,
  useNavigate,
  useSearchParams,
} from "react-router-dom";
import { Plus, SearchX, Server } from "lucide-react";
import { Virtuoso, type VirtuosoHandle } from "react-virtuoso";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { DataTableShell } from "@/components/ui/data-table-shell";
import * as features from "@/features";
import { EmptyState } from "@/components/ui/empty-state";
import {
  AnimatedButton,
  PageWrapper,
  motion,
  transitions,
} from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import { useMediaQuery } from "@/hooks/use-media-query";
import type {
  ModelMetadataRecord,
  ModelPriceRecord,
  MonoizeChannel,
  Provider,
  SystemSettings,
  TransformRegistryItem,
} from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { useActiveProfile, type Profile } from "@/lib/service";
import { DashboardScrollParentContext } from "@/lib/dashboard-scroll";
import {
  deleteProviderOptimistic,
  reorderProviders,
  setChannelEnabledOptimistic,
  updateProviderOptimistic,
  useDashboardGroups,
  useModelMetadata,
  useModelPrices,
  useProviders,
  useSettings,
  useTransformRegistry,
} from "@/lib/swr";
import { ChannelTestProvider } from "./providers/ChannelTestDialog";
import { ProviderCard } from "./providers/ProviderCard";
import { ProviderDialog } from "./providers/ProviderDialog";
import {
  ALL_GROUPS_VALUE,
  ProvidersTableHeader,
  ProvidersToolbar,
  type ProvidersStatusFilter,
} from "./providers/ProvidersToolbar";
import { indexProviders, searchProviders } from "./providers/search";
import {
  DEFAULT_REASONING_SUFFIX_MAP,
  effectiveChannelStatus,
} from "./providers/shared";

interface FocusRequest {
  providerId: string;
  channelId: string | null;
  index: number;
}

function providerNeedsAttention(provider: Provider): boolean {
  if ((provider.unpriced_model_ids?.length ?? 0) > 0) return true;
  if (
    (provider.model_runtime_statuses ?? []).some(
      (status) =>
        status.availability_status !== "healthy" ||
        status.pricing_status !== "complete",
    )
  ) {
    return true;
  }
  return provider.channels.some(
    (channel) =>
      effectiveChannelStatus(
        channel.enabled,
        channel.weight,
        channel._health_status ?? "healthy",
      ) === "unhealthy",
  );
}

function useProvidersDeepLink(params: {
  providersData: Provider[] | undefined;
  scrollParent: HTMLElement | null;
  list: React.RefObject<VirtuosoHandle | null>;
  onResetFilters: () => void;
  setExpanded: Dispatch<SetStateAction<Set<string>>>;
}) {
  const { providersData, scrollParent, list, onResetFilters, setExpanded } =
    params;
  const [searchParams, setSearchParams] = useSearchParams();
  const [focusRequest, setFocusRequest] = useState<FocusRequest | null>(null);
  const deepLinkProvider = searchParams.get("provider");
  const deepLinkChannel = searchParams.get("channel");
  const deepLinkKey =
    deepLinkProvider && providersData !== undefined
      ? `${deepLinkProvider}\n${deepLinkChannel ?? ""}`
      : null;
  const [appliedDeepLink, setAppliedDeepLink] = useState<string | null>(null);

  if (
    deepLinkProvider &&
    providersData !== undefined &&
    deepLinkKey !== appliedDeepLink
  ) {
    setAppliedDeepLink(deepLinkKey);
    const index = providersData.findIndex(
      (provider) => provider.id === deepLinkProvider,
    );
    if (index >= 0) {
      onResetFilters();
      setExpanded((current) => new Set(current).add(deepLinkProvider));
      setFocusRequest({
        providerId: deepLinkProvider,
        channelId: deepLinkChannel,
        index,
      });
    }
  }
  if (!deepLinkKey && appliedDeepLink) setAppliedDeepLink(null);

  useEffect(() => {
    if (!focusRequest || !scrollParent) return;
    list.current?.scrollToIndex({ index: focusRequest.index, align: "start" });
    const timer = window.setTimeout(() => setFocusRequest(null), 2000);
    return () => window.clearTimeout(timer);
  }, [focusRequest, scrollParent, list]);

  useEffect(() => {
    if (deepLinkKey === null) return;
    setSearchParams(
      (current) => {
        const next = new URLSearchParams(current);
        next.delete("provider");
        next.delete("channel");
        return next;
      },
      { replace: true },
    );
  }, [deepLinkKey, setSearchParams]);

  return focusRequest;
}

/** Whether the dialog for a new provider is open. A link opens it with `create` in its state. */
function useCreateOpen() {
  const [open, setOpen] = useState(false);
  const [answered, setAnswered] = useState<string | null>(null);
  const { state, key, pathname, search } = useLocation();
  const navigate = useNavigate();
  const asked = Boolean((state as { create?: boolean } | null)?.create);
  if (asked && answered !== key) {
    setAnswered(key);
    setOpen(true);
  }
  useEffect(() => {
    // Going back or reloading must not open it again.
    if (asked) void navigate(pathname + search, { replace: true, state: null });
  }, [asked, navigate, pathname, search]);
  return [open, setOpen] as const;
}

function useProvidersActions(
  providers: Provider[],
  deleteTarget: Provider | null,
) {
  const { t } = useTranslation();

  const moveProvider = (from: number, to: number) => {
    if (to < 0 || to >= providers.length || from === to) return;
    const next = [...providers];
    const [item] = next.splice(from, 1);
    next.splice(to, 0, item);
    reorderProviders(next).catch((error) =>
      toastApiError(error, t, t("providers.reorderFailed")),
    );
  };

  const confirmDelete = async () => {
    if (!deleteTarget) return;
    try {
      await deleteProviderOptimistic(deleteTarget.id, providers);
      toast.success(t("providers.deleteSuccess", { name: deleteTarget.name }));
    } catch (error) {
      toastApiError(error, t, t("providers.deleteFailed"));
    }
  };

  const handleToggle = async (provider: Provider, enabled: boolean) => {
    let updated: Provider;
    try {
      updated = await updateProviderOptimistic(
        provider.id,
        { enabled, expected_updated_at: provider.updated_at },
        providers,
      );
    } catch (error) {
      toastApiError(
        error,
        t,
        t("providers.toggleFailed", { name: provider.name }),
      );
      return;
    }
    toast.success(
      enabled
        ? t("providers.enabledToast", { name: provider.name })
        : t("providers.disabledToast", { name: provider.name }),
      {
        action: {
          label: t("providers.undo"),
          onClick: () => {
            updateProviderOptimistic(
              provider.id,
              { enabled: !enabled, expected_updated_at: updated.updated_at },
              providers,
            ).catch((error) =>
              toastApiError(
                error,
                t,
                t("providers.toggleFailed", { name: provider.name }),
              ),
            );
          },
        },
      },
    );
  };

  const handleToggleChannel = async (
    provider: Provider,
    channel: MonoizeChannel,
    enabled: boolean,
  ) => {
    try {
      await setChannelEnabledOptimistic(
        provider.id,
        channel.id,
        enabled,
        provider.updated_at,
      );
    } catch (error) {
      toastApiError(
        error,
        t,
        t("providers.channelToggleFailed", { name: channel.name }),
      );
    }
  };

  return { moveProvider, confirmDelete, handleToggle, handleToggleChannel };
}

function ProvidersDialogs({
  createOpen,
  setCreateOpen,
  editProvider,
  setEditProvider,
  deleteTarget,
  setDeleteTarget,
  onConfirmDelete,
  shared,
}: {
  createOpen: boolean;
  setCreateOpen: (open: boolean) => void;
  editProvider: Provider | null;
  setEditProvider: (provider: Provider | null) => void;
  deleteTarget: Provider | null;
  setDeleteTarget: (provider: Provider | null) => void;
  onConfirmDelete: () => Promise<void>;
  shared: {
    providers: Provider[];
    settings: SystemSettings | undefined;
    transformRegistry: TransformRegistryItem[];
    transformRegistryLoading: boolean;
    modelMetadata: ModelMetadataRecord[];
    modelPrices: ModelPriceRecord[];
    reasoningSuffixMap: Record<string, string>;
  };
}) {
  const { t } = useTranslation();
  return (
    <>
      <ProviderDialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        mode="create"
        current={null}
        {...shared}
      />
      <ProviderDialog
        open={editProvider !== null}
        onOpenChange={(open) => {
          if (!open) setEditProvider(null);
        }}
        mode="edit"
        current={editProvider}
        {...shared}
      />
      <ConfirmDeleteDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={t("providers.deleteConfirm")}
        description={t("providers.deleteConfirmDesc", {
          name: deleteTarget?.name ?? "",
        })}
        onConfirm={onConfirmDelete}
      />
    </>
  );
}

export function ProvidersPage() {
  return (
    <ChannelTestProvider>
      {features.profiles ? (
        <ActiveProfileProviders />
      ) : (
        <ProvidersPageContent profile={null} />
      )}
    </ChannelTestProvider>
  );
}

/** What the order means. One provider has none, and then the next step is more useful. */
const orderHint = (profile: Profile | null, count: number, t: TFunction) =>
  features.clients && count === 1 ? (
    <Link to="/dashboard/clients" className="text-primary hover:underline">
      {t("clients.next")}
    </Link>
  ) : profile ? (
    t("profiles.activeOrder", { name: profile.name })
  ) : (
    t("providers.description")
  );

/** Only the providers that the active profile uses have an order. */
function usedProviders(providers: Provider[], profile: Profile | null) {
  /** The name of the profile, when it does not use the provider. */
  const skippedBy = (id: string) =>
    profile?.providers.includes(id) ? undefined : profile?.name;
  const used = providers.filter(({ id }) => skippedBy(id) === undefined);
  return { skippedBy, usedCount: used.length };
}

/** The list in the order of the active profile, whose members come first. */
function ActiveProfileProviders() {
  return <ProvidersPageContent profile={useActiveProfile()} />;
}

function useProvidersPageData(profile: Profile | null) {
  const {
    data: providersData,
    error: providersError,
    isLoading,
    isValidating,
    mutate: reloadProviders,
  } = useProviders({ refreshInterval: 10000 });
  const providers = useMemo(() => providersData ?? [], [providersData]);
  const { data: settings } = useSettings();
  const { data: transformRegistry = [], isLoading: transformRegistryLoading } =
    useTransformRegistry();
  const { data: modelMetadata } = useModelMetadata();
  const { data: modelPrices = [] } = useModelPrices();
  const { data: groups = [] } = useDashboardGroups();
  const groupNames = useMemo(
    () => new Map(groups.map((group) => [group.id, group.name])),
    [groups],
  );
  const metadataById = useMemo(
    () => new Map(modelMetadata?.map((item) => [item.model_id, item])),
    [modelMetadata],
  );
  const directory = useMemo(
    () => indexProviders(providers, groupNames),
    [providers, groupNames],
  );
  const hasGroups = useMemo(
    () =>
      features.groups &&
      providers.some((provider) => provider.group_ids.length > 0),
    [providers],
  );
  return {
    ...usedProviders(providers, profile),
    providersData,
    providers,
    providersError,
    isLoading,
    isValidating,
    reloadProviders,
    settings,
    transformRegistry,
    transformRegistryLoading,
    modelMetadata,
    modelPrices,
    groups,
    metadataById,
    directory,
    hasGroups,
  };
}

function ProvidersPageContent({ profile }: { profile: Profile | null }) {
  const { t } = useTranslation();
  const data = useProvidersPageData(profile);
  const { providers, usedCount } = data;
  const [search, setSearch] = useState("");
  const [groupFilter, setGroupFilter] = useState(ALL_GROUPS_VALUE);
  const [statusFilter, setStatusFilter] =
    useState<ProvidersStatusFilter>("all");
  const query = search.trim();
  const isFiltered =
    Boolean(query) ||
    groupFilter !== ALL_GROUPS_VALUE ||
    statusFilter !== "all";
  const scrollParent = useContext(DashboardScrollParentContext);
  const list = useRef<VirtuosoHandle>(null);
  const [expanded, setExpanded] = useState(() => new Set<string>());
  const canDrag =
    useMediaQuery("(pointer: fine)") && usedCount > 1 && !isFiltered;
  const [createOpen, setCreateOpen] = useCreateOpen();
  const [editProvider, setEditProvider] = useState<Provider | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Provider | null>(null);
  const [draggingId, setDraggingId] = useState<string | null>(null);

  const searchResults = useMemo(
    () => searchProviders(data.directory, query),
    [data.directory, query],
  );
  const filteredRows = useMemo(
    () =>
      searchResults.rows.filter(({ provider }) => {
        if (
          groupFilter !== ALL_GROUPS_VALUE &&
          !provider.group_ids.includes(groupFilter)
        ) {
          return false;
        }
        if (statusFilter === "enabled" && !provider.enabled) return false;
        return statusFilter !== "attention" || providerNeedsAttention(provider);
      }),
    [searchResults.rows, groupFilter, statusFilter],
  );

  const focusRequest = useProvidersDeepLink({
    providersData: data.providersData,
    scrollParent,
    list,
    onResetFilters: () => {
      setSearch("");
      setGroupFilter(ALL_GROUPS_VALUE);
      setStatusFilter("all");
    },
    setExpanded,
  });
  const actions = useProvidersActions(providers, deleteTarget);

  const toggleExpanded = (id: string) =>
    setExpanded((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  const anyExpanded = filteredRows.some((row) => expanded.has(row.provider.id));
  const toggleExpandAll = () =>
    setExpanded(
      anyExpanded
        ? new Set()
        : new Set(filteredRows.map((row) => row.provider.id)),
    );
  const handleDrop = (targetProviderId: string) => {
    const from = providers.findIndex((p) => p.id === draggingId);
    const to = providers.findIndex((p) => p.id === targetProviderId);
    setDraggingId(null);
    if (from >= 0 && to >= 0) actions.moveProvider(from, to);
  };

  if (data.isLoading) {
    return (
      <PageWrapper instant className="space-y-6">
        <TablePageSkeleton rows={6} columns={6} headerActions={1} />
      </PageWrapper>
    );
  }

  return (
    <PageWrapper instant className="space-y-4 md:space-y-6">
      <motion.div
        initial={{ opacity: 0, y: -10 }}
        animate={{ opacity: 1, y: 0 }}
        transition={transitions.normal}
      >
        <PageHeader
          title={t("providers.title")}
          description={orderHint(profile, providers.length, t)}
          actions={
            data.providersError && !data.providersData ? undefined : (
              <AnimatedButton>
                <Button
                  onClick={() => setCreateOpen(true)}
                  className="max-[375px]:size-11"
                >
                  <Plus data-icon="inline-start" aria-hidden="true" />
                  <span className="max-[375px]:sr-only">
                    {t("providers.addProvider")}
                  </span>
                </Button>
              </AnimatedButton>
            )
          }
        />
      </motion.div>

      {data.providersError ? (
        <QueryError
          onRetry={data.reloadProviders}
          retrying={data.isValidating}
          stale={data.providersData !== undefined}
        />
      ) : null}

      {data.providersData !== undefined ? (
        <DataTableShell
          toolbar={
            providers.length > 0 ? (
              <ProvidersToolbar
                search={search}
                onSearchChange={(next) => {
                  setSearch(next);
                  scrollParent?.scrollTo({ top: 0 });
                }}
                groupFilter={groupFilter}
                onGroupFilterChange={setGroupFilter}
                statusFilter={statusFilter}
                onStatusFilterChange={setStatusFilter}
                groups={data.groups}
                visibleCount={filteredRows.length}
                totalCount={providers.length}
                anyExpanded={anyExpanded}
                onToggleExpandAll={toggleExpandAll}
              />
            ) : undefined
          }
          isEmpty={providers.length === 0}
          emptyState={
            <EmptyState
              icon={<Server className="size-10" aria-hidden="true" />}
              title={t("providers.noProviders")}
            />
          }
        >
          {filteredRows.length === 0 ? (
            <EmptyState
              variant="inline"
              icon={<SearchX className="size-8" aria-hidden="true" />}
              title={t("common.noMatchesTitle")}
              description={
                query ? t("common.noMatchesDescription", { query }) : undefined
              }
            />
          ) : (
            <div>
              <ProvidersTableHeader />
              {scrollParent ? (
                <Virtuoso
                  ref={list}
                  customScrollParent={scrollParent}
                  defaultItemHeight={68}
                  data={filteredRows}
                  computeItemKey={(_, row) => row.provider.id}
                  itemContent={(_, row) => (
                    <ProviderCard
                      provider={row.provider}
                      channels={searchResults.channelsFor(row)}
                      expanded={expanded.has(row.provider.id)}
                      onExpand={toggleExpanded}
                      index={row.index}
                      total={usedCount}
                      skippedBy={data.skippedBy(row.provider.id)}
                      onEdit={setEditProvider}
                      onDelete={setDeleteTarget}
                      onMove={isFiltered ? undefined : actions.moveProvider}
                      onToggle={actions.handleToggle}
                      onToggleChannel={actions.handleToggleChannel}
                      canDrag={canDrag}
                      dragging={draggingId === row.provider.id}
                      onDragStart={setDraggingId}
                      onDrop={handleDrop}
                      onDragEnd={() => setDraggingId(null)}
                      modelMetadataById={data.metadataById}
                      globalProbeModel={
                        data.settings?.monoize_active_probe_model
                      }
                      globalProbeStream={
                        data.settings?.monoize_active_probe_stream
                      }
                      highlightChannelId={
                        focusRequest?.providerId === row.provider.id
                          ? focusRequest.channelId
                          : null
                      }
                    />
                  )}
                />
              ) : null}
            </div>
          )}
        </DataTableShell>
      ) : null}

      <ProvidersDialogs
        createOpen={createOpen}
        setCreateOpen={setCreateOpen}
        editProvider={editProvider}
        setEditProvider={setEditProvider}
        deleteTarget={deleteTarget}
        setDeleteTarget={setDeleteTarget}
        onConfirmDelete={actions.confirmDelete}
        shared={{
          providers,
          settings: data.settings,
          transformRegistry: data.transformRegistry,
          transformRegistryLoading: data.transformRegistryLoading,
          modelMetadata: data.modelMetadata ?? [],
          modelPrices: data.modelPrices,
          reasoningSuffixMap:
            data.settings?.reasoning_suffix_map ?? DEFAULT_REASONING_SUFFIX_MAP,
        }}
      />
    </PageWrapper>
  );
}
