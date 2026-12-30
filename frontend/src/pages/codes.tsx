import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { Plus, Ticket } from "lucide-react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button, buttonVariants } from "@/components/ui/button";
import {
  DataTableShell,
  TableToolbarSearch,
} from "@/components/ui/data-table-shell";
import { EmptyState } from "@/components/ui/empty-state";
import { PageWrapper } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { QueryError } from "@/components/ui/query-error";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { StatusAlert } from "@/components/ui/status";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { DashboardApiError } from "@/lib/api";
import {
  CODE_STATUSES,
  useCodes,
  type CodeKind,
  type GrantCode,
} from "@/lib/api-codes";
import { toastApiError } from "@/lib/api-error";
import { usePublicSettings } from "@/lib/swr";
import { CodeUsesDialog } from "./codes/code-dialogs";
import { CodeEditor } from "./codes/code-editor";
import { CodeList, type CodeAction } from "./codes/code-list";
import { PaginationFooter } from "./wallet/pagination-footer";

const PAGE_SIZE = 20;
const kinds = ["invite", "redemption"] as const;

type ActiveDialog =
  | { action: "create" }
  | { action: Exclude<CodeAction, "toggle">; item: GrantCode };

function useCodeTableState() {
  const [kind, setKind] = useState<CodeKind>("invite");
  const [offset, setOffset] = useState(0);
  const [search, setSearch] = useState("");
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState("all");
  const codesQuery = useCodes(kind, PAGE_SIZE, offset, search, status);

  const reset = () => {
    setOffset(0);
    setSearch("");
    setStatus("all");
    setQuery("");
  };

  useEffect(() => {
    const value = query.trim();
    if (value === search) return;
    const timer = window.setTimeout(() => {
      setSearch(value);
      setOffset(0);
    }, 250);
    return () => window.clearTimeout(timer);
  }, [query, search]);

  return {
    kind,
    setKind,
    offset,
    setOffset,
    reset,
    codesQuery,
    filters: {
      query,
      search,
      status,
      offset,
      onSearch: setQuery,
      onStatus: (value: string) => {
        setStatus(value);
        setOffset(0);
      },
      onOffsetChange: setOffset,
    },
  };
}

export default function CodesPage() {
  const { t } = useTranslation();
  const [dialog, setDialog] = useState<ActiveDialog>();
  const [pending, setPending] = useState(false);
  const searchRef = useRef<HTMLInputElement>(null);
  const { data: settings } = usePublicSettings();
  const { kind, setKind, offset, setOffset, reset, codesQuery, filters } =
    useCodeTableState();
  const close = () => setDialog(undefined);

  const apply = async (item: GrantCode, action: "toggle" | "delete") => {
    if (pending) return;
    setPending(true);
    try {
      const updated = await codesQuery.change(
        item.id,
        action === "delete" ? null : { enabled: !item.enabled },
      );
      if (action === "delete") {
        close();
        if (updated && offset > 0 && updated.total <= offset) {
          setOffset(
            Math.max(
              0,
              Math.floor((updated.total - 1) / PAGE_SIZE) * PAGE_SIZE,
            ),
          );
        }
      }
    } catch (err) {
      toastApiError(
        err,
        t,
        err instanceof DashboardApiError && err.code === "plan_not_available"
          ? t("codes.cannotReactivate")
          : undefined,
      );
    } finally {
      setPending(false);
    }
  };
  const onAction = (action: CodeAction, item: GrantCode) => {
    if (action === "toggle") void apply(item, action);
    else setDialog({ action, item });
  };
  return (
    <PageWrapper className="min-w-0 space-y-3 md:space-y-6">
      <PageHeader
        title={t("nav.codes")}
        actions={
          <Button
            onClick={() => setDialog({ action: "create" })}
            aria-label={t(`codes.new.${kind}`)}
          >
            <Plus aria-hidden />
            {t("common.create")}
          </Button>
        }
      />
      <Tabs
        value={kind}
        onValueChange={(value) => {
          reset();
          setKind(value as CodeKind);
        }}
      >
        <TabsList
          aria-label={t("nav.codes")}
          className="max-sm:h-12 max-sm:w-full"
        >
          {kinds.map((tab) => (
            <TabsTrigger
              key={tab}
              value={tab}
              className="max-sm:h-10 max-sm:grow max-sm:px-2"
            >
              {t(`codes.${tab}`)}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabsContent value={kind} className="mt-3 space-y-3 md:mt-5">
          <CodesTableSection
            kind={kind}
            signUpClosed={
              kind === "invite" && settings?.registration_mode === "closed"
            }
            query={codesQuery}
            filters={{ ...filters, searchRef }}
            pending={pending}
            onAction={onAction}
          />
        </TabsContent>
      </Tabs>
      <CodesDialogs
        kind={kind}
        dialog={dialog}
        pending={pending}
        onClose={close}
        onSave={codesQuery.change}
        onCreated={reset}
        onDelete={(item) => apply(item, "delete")}
        onDeletedFocus={() => searchRef.current?.focus()}
      />
    </PageWrapper>
  );
}

interface CodesTableFilters {
  searchRef: React.RefObject<HTMLInputElement | null>;
  query: string;
  search: string;
  status: string;
  offset: number;
  onSearch: (value: string) => void;
  onStatus: (value: string) => void;
  onOffsetChange: (offset: number) => void;
}

function CodesTableSection({
  kind,
  signUpClosed,
  query,
  filters,
  pending,
  onAction,
}: {
  kind: CodeKind;
  signUpClosed: boolean;
  query: ReturnType<typeof useCodes>;
  filters: CodesTableFilters;
  pending: boolean;
  onAction: (action: CodeAction, item: GrantCode) => void;
}) {
  const { t } = useTranslation();
  const { data, error, isLoading, isValidating, mutate } = query;
  return (
    <>
      {signUpClosed && (
        <StatusAlert
          variant="warning"
          description={
            <>
              {t("codes.signUpClosed")}{" "}
              <Link
                className="underline"
                to="/dashboard/admin-settings?setting=registration_mode"
              >
                {t("nav.systemSettings")}
              </Link>
            </>
          }
        />
      )}
      {error && (
        <QueryError onRetry={mutate} retrying={isValidating} stale={!!data} />
      )}
      <DataTableShell
        toolbar={
          <Filters
            searchRef={filters.searchRef}
            status={filters.status}
            query={filters.query}
            onSearch={filters.onSearch}
            onStatus={filters.onStatus}
          />
        }
        isEmpty={!isLoading && !data?.items.length}
        emptyState={
          error && !data ? (
            <></>
          ) : (
            <EmptyState
              icon={<Ticket aria-hidden className="size-8" />}
              title={t(
                filters.search || filters.status !== "all"
                  ? "common.noMatchesTitle"
                  : `codes.empty.${kind}`,
              )}
            />
          )
        }
      >
        {isLoading ? (
          <div className="space-y-3 p-3" aria-busy="true">
            {Array.from({ length: 5 }, (_, i) => (
              <Skeleton className="h-12 w-full" key={i} />
            ))}
          </div>
        ) : (
          data && (
            <CodeList
              items={data.items}
              kind={kind}
              pending={pending}
              onAction={onAction}
            />
          )
        )}
      </DataTableShell>
      {data && (
        <PaginationFooter
          total={data.total}
          pageSize={PAGE_SIZE}
          offset={filters.offset}
          onOffsetChange={filters.onOffsetChange}
        />
      )}
    </>
  );
}

function CodesDialogs({
  kind,
  dialog,
  pending,
  onClose,
  onSave,
  onCreated,
  onDelete,
  onDeletedFocus,
}: {
  kind: CodeKind;
  dialog?: ActiveDialog;
  pending: boolean;
  onClose: () => void;
  onSave: ReturnType<typeof useCodes>["change"];
  onCreated: () => void;
  onDelete: (item: GrantCode) => Promise<void>;
  onDeletedFocus: () => void;
}) {
  if (!dialog) return null;
  if (dialog.action === "create" || dialog.action === "edit") {
    return (
      <CodeEditor
        kind={kind}
        item={dialog.action === "edit" ? dialog.item : undefined}
        onClose={onClose}
        onSave={onSave}
        onCreated={onCreated}
      />
    );
  }
  if (dialog.action === "uses") {
    return <CodeUsesDialog kind={kind} item={dialog.item} onClose={onClose} />;
  }
  return (
    <DeleteCode
      item={dialog.item}
      pending={pending}
      onCancel={onClose}
      onDelete={() => onDelete(dialog.item)}
      onDeletedFocus={onDeletedFocus}
    />
  );
}

function Filters({
  searchRef,
  status,
  query,
  onSearch,
  onStatus,
}: {
  searchRef: React.RefObject<HTMLInputElement | null>;
  query: string;
  status: string;
  onSearch: (value: string) => void;
  onStatus: (value: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      <TableToolbarSearch
        ref={searchRef}
        type="search"
        aria-label={t("codes.search")}
        placeholder={t("codes.search")}
        containerClassName="min-w-0 flex-1 md:max-w-sm"
        className="max-sm:h-11"
        value={query}
        onChange={(event) => onSearch(event.target.value)}
      />
      <Select value={status} onValueChange={onStatus}>
        <SelectTrigger
          className="w-32 max-sm:h-11 sm:w-44"
          aria-label={t("common.status")}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {["all", ...CODE_STATUSES].map((value) => (
            <SelectItem key={value} value={value}>
              {t(`codes.status.${value}`)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </>
  );
}

function DeleteCode({
  item,
  pending,
  onCancel,
  onDelete,
  onDeletedFocus,
}: {
  item: GrantCode;
  pending: boolean;
  onCancel: () => void;
  onDelete: () => Promise<void>;
  onDeletedFocus: () => void;
}) {
  const { t } = useTranslation();
  const confirmed = useRef(false);
  return (
    <AlertDialog
      open
      onOpenChange={(open) => {
        if (!open && !pending) onCancel();
      }}
    >
      <AlertDialogContent
        onCloseAutoFocus={(event) => {
          if (!confirmed.current) return;
          event.preventDefault();
          onDeletedFocus();
        }}
      >
        <AlertDialogHeader>
          <AlertDialogTitle>{t("codes.delete")}</AlertDialogTitle>
          <AlertDialogDescription className="[overflow-wrap:anywhere]">
            {t("codes.deleteHint", { code: item.code })}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel
            disabled={pending}
            onClick={() => {
              confirmed.current = false;
            }}
          >
            {t("common.cancel")}
          </AlertDialogCancel>
          <AlertDialogAction
            className={buttonVariants({ variant: "destructive" })}
            disabled={pending}
            onClick={(event) => {
              event.preventDefault();
              confirmed.current = true;
              void onDelete();
            }}
          >
            {t("common.delete")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
