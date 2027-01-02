import { useId, useRef, useState, type FormEvent } from "react";
import { Pencil, Trash2 } from "lucide-react";
import { useAccountMethods } from "@/lib/oauth";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import {
  Dialog,
  DialogCancel,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Field, FieldDescription, FieldError, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { QueryError } from "@/components/ui/query-error";
import { RowAction } from "@/components/ui/row-action";
import { Skeleton } from "@/components/ui/skeleton";
import { api, type Passkey } from "@/lib/api";
import { apiErrorMessage, apiErrorParam, toastApiError } from "@/lib/api-error";
import { registerPasskey, supportsPasskeys } from "@/lib/passkeys";
import { usePasskeys } from "@/lib/swr";

function usePasskeyEditor() {
  const { data: methods } = useAccountMethods();
  const { t } = useTranslation();
  const { data, error, isLoading, isValidating, mutate } = usePasskeys();
  const [editor, setEditor] = useState<Passkey | "new" | null>(null);
  const [removing, setRemoving] = useState<Passkey | null>(null);
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [saving, setSaving] = useState(false);
  const [issue, setIssue] = useState<{ field: string; message: string } | null>(null);
  const nameField = useRef<HTMLInputElement>(null);
  const passwordField = useRef<HTMLInputElement>(null);
  const id = useId();
  const creating = editor === "new";
  const original = editor && editor !== "new" ? editor.name : "";
  const dirty = name !== original || password !== "";
  const canSave = name.trim() && (creating ? (methods?.verified || password) : name.trim() !== original);

  function edit(key: Passkey | "new" | null) {
    setEditor(key);
    setName(key && key !== "new" ? key.name : "");
    setPassword("");
    setIssue(null);
  }

  async function save(event: FormEvent) {
    event.preventDefault();
    if (!editor || saving || !canSave) return;
    const label = name.trim();
    setIssue(null);
    setSaving(true);
    try {
      if (editor === "new") {
        const pending = { id: "pending", name: label, rp_id: window.location.hostname };
        await mutate(async (keys = []) => [...keys, await registerPasskey(label, password)], {
          optimisticData: (keys = []) => [...keys, pending],
          rollbackOnError: true,
        });
      } else {
        const rename = (keys: Passkey[] = []) =>
          keys.map((key) => (key.id === editor.id ? { ...key, name: label } : key));
        await mutate(
          async (keys) => {
            await api.renamePasskey(editor.id, label);
            return rename(keys);
          },
          { optimisticData: rename, rollbackOnError: true },
        );
      }
      edit(null);
    } catch (err) {
      const field = apiErrorParam(err);
      if (field === "password" || field === "name") {
        setIssue({ field, message: apiErrorMessage(err, t) });
        if (field === "password") setPassword("");
        (field === "name" ? nameField : passwordField).current?.focus();
      } else {
        toastApiError(err, t);
      }
    } finally {
      setSaving(false);
    }
  }

  async function remove() {
    if (!removing) return;
    const exclude = (keys: Passkey[] = []) => keys.filter((key) => key.id !== removing.id);
    try {
      await mutate(
        async (keys) => {
          await api.deletePasskey(removing.id);
          return exclude(keys);
        },
        { optimisticData: exclude, rollbackOnError: true },
      );
    } catch (err) {
      toastApiError(err, t);
    }
  }

  return { edit, methods, data, error, isLoading, isValidating, mutate, setRemoving, removing, remove,
    editor, creating, dirty, canSave, saving, save, id, name, setName, nameField, password, setPassword, passwordField, issue, setIssue };
}

function PasskeyDialog({ state }: { state: ReturnType<typeof usePasskeyEditor> }) {
  const { t } = useTranslation();
  const { methods, editor, creating, edit, dirty, canSave, saving, save, id, name, setName, nameField,
    password, setPassword, passwordField, issue, setIssue } = state;
  return (
      <Dialog
        open={editor !== null}
        onOpenChange={(open) => {
          if (!open && !saving) edit(null);
        }}
      >
        <DialogContent dirty={dirty && !saving}>
          <DialogHeader>
            <DialogTitle>{t(creating ? "passkeys.add" : "passkeys.rename")}</DialogTitle>
            <DialogDescription>{editor === "new" ? window.location.hostname : editor?.rp_id}</DialogDescription>
          </DialogHeader>
          <form className="space-y-4" onSubmit={save} noValidate>
            <Field>
              <FieldLabel htmlFor={`${id}-name`}>{t("common.name")}</FieldLabel>
              <Input
                id={`${id}-name`}
                autoFocus
                ref={nameField}
                readOnly={saving}
                autoComplete="off"
                maxLength={64}
                value={name}
                aria-invalid={issue?.field === "name"}
                onChange={(event) => {
                  setName(event.target.value);
                  setIssue(null);
                }}
              />
              {issue?.field === "name" && <FieldError>{issue.message}</FieldError>}
            </Field>
            {creating && methods?.has_password && (
              <Field>
                <FieldLabel htmlFor={`${id}-password`}>{t("userSettings.currentPassword")}</FieldLabel>
                <Input
                  id={`${id}-password`}
                  ref={passwordField}
                  readOnly={saving}
                  type="password"
                  autoComplete="current-password"
                  value={password}
                  aria-invalid={issue?.field === "password"}
                  onChange={(event) => {
                    setPassword(event.target.value);
                    setIssue(null);
                  }}
                />
                {issue?.field === "password" && <FieldError>{issue.message}</FieldError>}
              </Field>
            )}
            <DialogFooter>
              <DialogCancel disabled={saving} />
              <Button type="submit" disabled={saving || !canSave}>
                {t(saving ? "common.saving" : creating ? "common.add" : "common.save")}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
  );
}

export function PasskeySettings() {
  const { t } = useTranslation();
  const state = usePasskeyEditor();
  const { id, edit, methods, data, error, isLoading, isValidating, mutate, setRemoving, removing, remove } = state;
  return (
    <section aria-labelledby={id} className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h3 id={id} className="text-sm font-medium">
          {t("passkeys.title")}
        </h3>
        {isLoading ? (
          <Skeleton className="h-9 w-24" />
        ) : supportsPasskeys() ? (
          <Button type="button" variant="outline" disabled={!methods?.has_password && !methods?.verified} onClick={() => edit("new")}>
            {t("common.add")}
          </Button>
        ) : (
          <FieldDescription>{t("passkeys.unsupported")}</FieldDescription>
        )}
      </div>
      {error && <QueryError stale={!!data} retrying={isValidating} onRetry={() => void mutate()} />}
      {data && data.length > 0 && (
        <ul className="divide-y">
          {data.map((key) => (
            <li key={key.id} className="flex items-center gap-1 py-1">
              <div className="min-w-0 flex-1 text-sm [overflow-wrap:anywhere]">
                <span className="font-medium">{key.name}</span>
                <span className="ml-2 text-muted-foreground">{key.rp_id}</span>
              </div>
              <RowAction label={t("common.editItem", { name: key.name })} onClick={() => edit(key)}>
                <Pencil />
              </RowAction>
              <RowAction
                destructive
                label={t("passkeys.remove", { name: key.name })}
                onClick={() => setRemoving(key)}
              >
                <Trash2 />
              </RowAction>
            </li>
          ))}
        </ul>
      )}
      <PasskeyDialog state={state} />
      <ConfirmDeleteDialog
        open={!!removing}
        onOpenChange={(open) => {
          if (!open) setRemoving(null);
        }}
        title={t("passkeys.remove", { name: removing?.name })}
        description={t("passkeys.removeHint", { domain: removing?.rp_id })}
        onConfirm={remove}
      />
    </section>
  );
}
