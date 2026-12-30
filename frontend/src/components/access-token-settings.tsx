import { useId, useState, type FormEvent } from "react";
import { Plus, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { CopyButton } from "@/components/ui/copy-button";
import {
  DataList,
  DataListActions,
  DataListBody,
  DataListCell,
  DataListDetails,
  DataListHead,
  DataListHeader,
  DataListRow,
} from "@/components/ui/data-list";
import {
  Dialog,
  DialogCancel,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { EmptyState } from "@/components/ui/empty-state";
import { Field, FieldError, FieldLabel } from "@/components/ui/field";
import { SwitchField } from "@/components/ui/form-cards";
import { Input } from "@/components/ui/input";
import { QueryError } from "@/components/ui/query-error";
import { RowAction } from "@/components/ui/row-action";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import type { User } from "@/lib/api";
import { useAccessTokens, type AccessToken } from "@/lib/api-access-tokens";
import { toastApiError } from "@/lib/api-error";
import { formatDateTime } from "@/lib/format-time";

interface CreateDialogProps {
  isAdmin: boolean;
  disabled: boolean;
  create: ReturnType<typeof useAccessTokens>["create"];
}

interface TokenFormState {
  name: string;
  expiry: string;
  readOnly: boolean;
  admin: boolean;
}

const DEFAULT_TOKEN_FORM: TokenFormState = {
  name: "",
  expiry: "90",
  readOnly: true,
  admin: false,
};

function TokenRevealDialogContent({
  secret,
  onDone,
}: {
  secret: string;
  onDone: () => void;
}) {
  const { t } = useTranslation();
  return (
    <DialogContent
      onInteractOutside={(event) => event.preventDefault()}
      onEscapeKeyDown={(event) => event.preventDefault()}
    >
      <DialogHeader>
        <DialogTitle>{t("accessTokens.created")}</DialogTitle>
        <DialogDescription role="status">
          {t("accessTokens.copyHint")}
        </DialogDescription>
      </DialogHeader>
      <div className="flex min-w-0 items-center gap-2 rounded-md border bg-muted p-3">
        <code dir="ltr" className="min-w-0 flex-1 select-all break-all text-sm">
          {secret}
        </code>
        <CopyButton value={secret} />
      </div>
      <DialogFooter className="p-1.5">
        <Button type="button" onClick={onDone}>
          {t("accessTokens.saved")}
        </Button>
      </DialogFooter>
    </DialogContent>
  );
}

function TokenCreateFormContent({
  form,
  isAdmin,
  saving,
  dirty,
  tooLong,
  onChange,
  onSubmit,
}: {
  form: TokenFormState;
  isAdmin: boolean;
  saving: boolean;
  dirty: boolean;
  tooLong: boolean;
  onChange: (patch: Partial<TokenFormState>) => void;
  onSubmit: (event: FormEvent) => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  return (
    <DialogContent dirty={dirty && !saving}>
      <DialogHeader>
        <DialogTitle>{t("accessTokens.create")}</DialogTitle>
        <DialogDescription>{t("accessTokens.nameHint")}</DialogDescription>
      </DialogHeader>
      <form onSubmit={onSubmit} className="flex min-h-0 flex-col gap-4">
        <div className="scrollbar-gutter-stable space-y-4 overflow-y-auto p-1">
          <Field>
            <FieldLabel htmlFor={`${id}-name`}>{t("common.name")}</FieldLabel>
            <Input
              id={`${id}-name`}
              autoFocus
              autoComplete="off"
              value={form.name}
              readOnly={saving}
              aria-invalid={tooLong}
              onChange={(event) => onChange({ name: event.target.value })}
            />
            {tooLong && <FieldError>{t("accessTokens.nameLimit")}</FieldError>}
          </Field>
          <Field>
            <FieldLabel htmlFor={`${id}-expiry`}>
              {t("accessTokens.expires")}
            </FieldLabel>
            <Select
              value={form.expiry}
              onValueChange={(expiry) => onChange({ expiry })}
              disabled={saving}
            >
              <SelectTrigger id={`${id}-expiry`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {[30, 90, 365].map((days) => (
                  <SelectItem key={days} value={String(days)}>
                    {t("accessTokens.days", { days })}
                  </SelectItem>
                ))}
                <SelectItem value="never">{t("apiKeys.noExpiry")}</SelectItem>
              </SelectContent>
            </Select>
          </Field>
          <SwitchField
            id={`${id}-read-only`}
            label={t("accessTokens.readOnly")}
            checked={form.readOnly}
            description={t("accessTokens.readOnlyHint")}
            onCheckedChange={(readOnly) => onChange({ readOnly })}
            disabled={saving}
          />
          {isAdmin && (
            <SwitchField
              id={`${id}-admin`}
              label={t("accessTokens.admin")}
              checked={form.admin}
              description={t(
                form.readOnly
                  ? "accessTokens.adminReadHint"
                  : "accessTokens.adminWriteHint",
              )}
              onCheckedChange={(admin) => onChange({ admin })}
              disabled={saving}
            />
          )}
        </div>
        <DialogFooter className="p-1.5">
          <DialogCancel disabled={saving} />
          <Button
            type="submit"
            disabled={saving || !form.name.trim() || tooLong}
          >
            {t(saving ? "common.creating" : "common.create")}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  );
}

function CreateDialog({ isAdmin, disabled, create }: CreateDialogProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [form, setForm] = useState(DEFAULT_TOKEN_FORM);
  const [saving, setSaving] = useState(false);
  const [secret, setSecret] = useState("");
  const dirty =
    !!form.name || form.expiry !== "90" || !form.readOnly || form.admin;
  const tooLong = form.name.length > 64 && [...form.name.trim()].length > 64;

  function changeOpen(next: boolean) {
    if (saving) return;
    setOpen(next);
    if (!next) {
      setSecret("");
      setForm(DEFAULT_TOKEN_FORM);
    }
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (saving || tooLong || !form.name.trim()) return;
    setSaving(true);
    try {
      setSecret(
        await create({
          name: form.name.trim(),
          expires_in_days: form.expiry === "never" ? null : Number(form.expiry),
          read_only: form.readOnly,
          admin: isAdmin && form.admin,
        }),
      );
    } catch (error) {
      toastApiError(error, t);
    } finally {
      setSaving(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={changeOpen}>
      <DialogTrigger asChild>
        <Button type="button" variant="outline" disabled={disabled}>
          <Plus data-icon="inline-start" aria-hidden />
          {t("accessTokens.create")}
        </Button>
      </DialogTrigger>
      {secret ? (
        <TokenRevealDialogContent
          secret={secret}
          onDone={() => changeOpen(false)}
        />
      ) : (
        <TokenCreateFormContent
          form={form}
          isAdmin={isAdmin}
          saving={saving}
          dirty={dirty}
          tooLong={tooLong}
          onChange={(patch) => setForm((current) => ({ ...current, ...patch }))}
          onSubmit={submit}
        />
      )}
    </Dialog>
  );
}

function TokenList({
  items,
  onRevoke,
}: {
  items: AccessToken[];
  onRevoke: (item: AccessToken) => void;
}) {
  const { t } = useTranslation();
  const [now] = useState(() => Date.now());
  return (
    <DataList columns="minmax(9rem,1fr) minmax(7rem,0.65fr) repeat(3, minmax(8rem,0.8fr)) 2.5rem">
      <DataListHeader>
        <DataListHead>{t("common.name")}</DataListHead>
        <DataListHead>{t("accessTokens.permissions")}</DataListHead>
        <DataListHead>{t("common.created")}</DataListHead>
        <DataListHead>{t("accessTokens.expires")}</DataListHead>
        <DataListHead>{t("accessTokens.lastUsed")}</DataListHead>
        <DataListHead>
          <span className="sr-only">{t("common.actions")}</span>
        </DataListHead>
      </DataListHeader>
      <DataListBody>
        {items.map((item) => {
          const expired =
            item.expires_at !== null && Date.parse(item.expires_at) <= now;
          const action = (
            <RowAction
              destructive
              label={t("accessTokens.revokeName", { name: item.name })}
              onClick={() => onRevoke(item)}
            >
              <Trash2 />
            </RowAction>
          );
          const prefix = (
            <code dir="ltr" className="text-muted-foreground">
              {item.prefix}…
            </code>
          );
          const status = expired ? (
            <Badge variant="outline">{t("apiKeys.expired")}</Badge>
          ) : null;
          const admin = item.admin ? <Badge>{t("roles.admin")}</Badge> : null;
          return (
            <DataListRow key={item.id}>
              <DataListDetails
                title={item.name}
                subtitle={prefix}
                value={status ?? admin}
                trailing={action}
              >
                <DataListCell primary className="hidden md:block">
                  <div className="font-medium [overflow-wrap:anywhere]">
                    {item.name}
                  </div>
                  {prefix}
                </DataListCell>
                <DataListCell label={t("accessTokens.permissions")}>
                  <div className="flex flex-wrap justify-end gap-1 [@container(min-width:56rem)]:justify-start">
                    {admin}
                    <Badge variant="outline">
                      {t(
                        item.read_only
                          ? "accessTokens.readOnly"
                          : "accessTokens.readWrite",
                      )}
                    </Badge>
                  </div>
                </DataListCell>
                <DataListCell label={t("common.created")}>
                  {formatDateTime(item.created_at)}
                </DataListCell>
                <DataListCell label={t("accessTokens.expires")}>
                  {item.expires_at
                    ? formatDateTime(item.expires_at)
                    : t("apiKeys.noExpiry")}
                  {expired && <div className="hidden md:block">{status}</div>}
                </DataListCell>
                <DataListCell label={t("accessTokens.lastUsed")}>
                  {item.last_used_at
                    ? formatDateTime(item.last_used_at)
                    : t("common.never")}
                </DataListCell>
                <DataListActions className="hidden md:flex">
                  {action}
                </DataListActions>
              </DataListDetails>
            </DataListRow>
          );
        })}
      </DataListBody>
    </DataList>
  );
}

export function AccessTokenSettings({ user }: { user: User }) {
  const { t } = useTranslation();
  const { data, error, isLoading, isValidating, mutate, create, revoke } =
    useAccessTokens(user.id);
  const [removing, setRemoving] = useState<AccessToken | null>(null);
  const atLimit = (data?.length ?? 0) >= 50;

  async function confirmRevoke() {
    if (!removing) return;
    try {
      await revoke(removing.id);
    } catch (err) {
      toastApiError(err, t);
    }
  }

  return (
    <Card className="min-w-0">
      <CardHeader className="gap-2 max-md:p-4 max-md:pb-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <CardTitle>{t("accessTokens.title")}</CardTitle>
          <CreateDialog
            isAdmin={user.role !== "user"}
            disabled={!data || atLimit}
            create={create}
          />
        </div>
        <CardDescription>{t("accessTokens.description")}</CardDescription>
        {atLimit && (
          <CardDescription>
            {t("apiErrors.max_access_tokens_reached")}
          </CardDescription>
        )}
      </CardHeader>
      <CardContent className="space-y-3 max-md:p-4 max-md:pt-0">
        {isLoading && <Skeleton className="h-16 w-full" />}
        {error && (
          <QueryError
            stale={!!data}
            retrying={isValidating}
            onRetry={() => mutate()}
          />
        )}
        {data?.length === 0 && (
          <EmptyState
            variant="inline"
            className="py-4"
            title={t("accessTokens.empty")}
          />
        )}
        {data && data.length > 0 && (
          <TokenList items={data} onRevoke={setRemoving} />
        )}
      </CardContent>
      <ConfirmDeleteDialog
        open={!!removing}
        onOpenChange={(open) => {
          if (!open) setRemoving(null);
        }}
        title={t("accessTokens.revokeTitle")}
        description={
          <span className="[overflow-wrap:anywhere]">
            {t("accessTokens.revokeHint", {
              name: removing?.name,
              prefix: removing?.prefix,
            })}
          </span>
        }
        confirmLabel={t("accessTokens.revoke")}
        onConfirm={confirmRevoke}
      />
    </Card>
  );
}
