import { useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowRight } from "lucide-react";
import { toast } from "sonner";
import { CapabilityField } from "@/components/capabilities/capability-fields";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { NumberField } from "@/components/ui/number-field";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import type { ModelAliasRule, ModelAliasView } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { upsertCapabilityAliasOptimistic } from "@/lib/swr";
import type { AliasEditorTarget } from "./shared";

type AliasForm = ModelAliasRule & { description: string };

/** Field errors keyed by the invalid control's element id. */
type FieldErrors = Record<string, string>;

function formFromAlias(alias: ModelAliasView | null): AliasForm {
  return {
    id: alias?.id ?? "",
    enabled: alias?.enabled ?? true,
    priority: alias?.priority ?? 0,
    pattern: alias?.pattern ?? "",
    target_model: alias?.target_model ?? "",
    description: alias?.description ?? "",
  };
}

/** Create or edit one model alias. */
export function AliasEditorDialog({
  target,
  aliases,
  onOpenChange,
}: {
  target: AliasEditorTarget | null;
  aliases: ModelAliasView[];
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useTranslation();
  const formId = useId();
  const [form, setForm] = useState<AliasForm>(() => formFromAlias(null));
  const [initialForm, setInitialForm] = useState<AliasForm>(form);
  const [errors, setErrors] = useState<FieldErrors>({});
  const [priorityValid, setPriorityValid] = useState(true);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!target) return;
    const initial = formFromAlias(target.mode === "edit" ? target.alias : null);
    setForm(initial);
    setInitialForm(initial);
    setErrors({});
  }, [target]);

  const isCreate = target?.mode === "create";
  const dirty = target !== null && JSON.stringify(form) !== JSON.stringify(initialForm);
  const id = (suffix: string) => `${formId}-${suffix}`;

  const update = (patch: Partial<AliasForm>) => {
    setErrors((previous) => {
      const keys = Object.keys(patch).map((key) => id(key));
      if (!keys.some((key) => key in previous)) return previous;
      const next = { ...previous };
      for (const key of keys) delete next[key];
      return next;
    });
    setForm((previous) => ({ ...previous, ...patch }));
  };

  /** Errors in DOM order, so the first key is the first invalid control. */
  const validate = (): FieldErrors => {
    const next: FieldErrors = {};
    if (isCreate) {
      const aliasId = form.id.trim();
      if (!aliasId) next[id("id")] = t("capabilities.editor.errorIdRequired");
      else if (/\s/.test(aliasId)) next[id("id")] = t("capabilities.editor.errorIdWhitespace");
      else if (aliases.some((alias) => alias.id === aliasId)) next[id("id")] = t("capabilities.aliases.errorIdExists");
    }
    if (!form.pattern.trim()) next[id("pattern")] = t("capabilities.aliases.errorPattern");
    if (!form.target_model.trim()) next[id("target_model")] = t("capabilities.aliases.errorTarget");
    return next;
  };

  const save = async () => {
    if (saving || !target) return;
    if (!priorityValid) {
      document.getElementById(id("priority"))?.focus();
      return;
    }
    const nextErrors = validate();
    setErrors(nextErrors);
    const firstInvalid = Object.keys(nextErrors)[0];
    if (firstInvalid) {
      document.getElementById(firstInvalid)?.focus();
      return;
    }
    setSaving(true);
    try {
      await upsertCapabilityAliasOptimistic(
        target.mode === "edit" ? target.alias.id : form.id.trim(),
        {
          enabled: form.enabled,
          priority: form.priority,
          pattern: form.pattern.trim(),
          target_model: form.target_model.trim(),
          description: form.description.trim() || undefined,
        },
        aliases,
        (error) => toastApiError(error, t, t("capabilities.aliases.saveFailed")),
      );
      toast.success(t("capabilities.aliases.saveSuccess"));
      onOpenChange(false);
    } catch {
      return;
    } finally {
      setSaving(false);
    }
  };

  const textField = (key: "id" | "pattern" | "target_model", label: string, placeholder: string, hint?: string) => (
    <CapabilityField id={id(key)} label={label} hint={hint}>
      <Input
        id={id(key)}
        value={form[key]}
        placeholder={placeholder}
        className="font-mono"
        autoComplete="off"
        aria-required
        aria-invalid={errors[id(key)] ? true : undefined}
        aria-describedby={errors[id(key)] ? id(`${key}-error`) : undefined}
        onChange={(event) => update({ [key]: event.target.value })}
      />
      {errors[id(key)] ? <FieldError id={id(`${key}-error`)}>{errors[id(key)]}</FieldError> : null}
    </CapabilityField>
  );

  return (
    <Dialog open={!!target} onOpenChange={onOpenChange}>
      <DialogContent
        dirty={dirty}
        className="flex max-h-[calc(100dvh-2rem)] flex-col overflow-hidden p-0 sm:max-h-[calc(100dvh-3rem)] sm:max-w-xl"
      >
        <DialogHeader className="shrink-0 border-b px-6 py-4">
          <DialogTitle className={isCreate ? undefined : "truncate font-mono text-base"}>
            {target?.mode === "edit" ? target.alias.id : t("capabilities.aliases.createTitle")}
          </DialogTitle>
          <DialogDescription>{t("capabilities.aliases.editorDescription")}</DialogDescription>
        </DialogHeader>

        <form
          noValidate
          className="flex min-h-0 flex-1 flex-col"
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          {/* `relative` keeps Radix's hidden native inputs inside this scroller; otherwise
              they overflow the clipped dialog frame, which focus then scrolls out of place. */}
          <div className="relative min-h-0 flex-1 space-y-4 overflow-y-auto scrollbar-gutter-stable px-6 py-4">
            {isCreate
              ? textField("id", t("capabilities.editor.id"), "alias:opus-latest", t("capabilities.aliases.idHint"))
              : null}
            <div className="grid gap-4 sm:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] sm:items-start">
              {textField("pattern", t("capabilities.aliases.pattern"), "opus-latest", t("capabilities.aliases.patternHint"))}
              <ArrowRight className="hidden size-4 text-muted-foreground sm:mt-9 sm:block" aria-hidden="true" />
              {textField("target_model", t("capabilities.aliases.target"), "claude-opus-5.5")}
            </div>
            <CapabilityField id={id("description")} label={t("capabilities.editor.description")}>
              <Textarea
                id={id("description")}
                rows={2}
                value={form.description}
                onChange={(event) => update({ description: event.target.value })}
              />
            </CapabilityField>
            <div className="grid gap-4 sm:grid-cols-2">
              <CapabilityField id={id("priority")} label={t("capabilities.editor.priority")} hint={t("capabilities.aliases.priorityHint")}>
                <NumberField
                  id={id("priority")}
                  value={form.priority}
                  onValueChange={(priority) => {
                    if (priority !== null) update({ priority });
                  }}
                  onValidityChange={setPriorityValid}
                />
              </CapabilityField>
              <div className="flex items-center justify-between gap-4 self-start rounded-lg border p-3 sm:mt-7">
                <Label htmlFor={id("enabled")}>{t("common.enabled")}</Label>
                <Switch id={id("enabled")} checked={form.enabled} onCheckedChange={(enabled) => update({ enabled })} />
              </div>
            </div>
          </div>

          <DialogFooter className="shrink-0 border-t px-6 pb-6 pt-4">
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" disabled={saving}>
              {saving ? t("common.saving") : t("common.save")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
