import { useId } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogCancel,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Checkbox } from "@/components/ui/checkbox";
import { FieldError } from "@/components/ui/field";
import { SectionCard, SwitchField } from "@/components/ui/form-cards";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { UserMultiSelect } from "@/components/users/user-multi-select";
import type { Group, User } from "@/lib/api";

export interface GroupFormState {
  name: string;
  description: string;
  billing_ratio: string;
  user_selectable: boolean;
  /** Only for a new group. The automatic list has its own editor. */
  add_to_auto: boolean;
  authorized_user_ids: string[];
}

export type GroupFormField = "name" | "description" | "billing_ratio";

interface GroupFormDialogProps {
  open: boolean;
  editTarget: Group | null;
  form: GroupFormState;
  errors: Partial<Record<GroupFormField, string>>;
  dirty: boolean;
  saving: boolean;
  users: User[];
  usersLoading: boolean;
  onOpenChange: (open: boolean) => void;
  onUpdateField: <K extends keyof GroupFormState>(
    key: K,
    value: GroupFormState[K],
  ) => void;
  onSubmit: () => void;
}

function GroupBillingRatioField({
  id,
  value,
  error,
  describedBy,
  onChange,
}: {
  id: string;
  value: string;
  error?: string;
  describedBy?: string;
  onChange: (value: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="grid gap-2">
      <Label htmlFor={id}>
        {t("groups.billingRatio")}
        <span aria-hidden="true" className="text-error-foreground">
          *
        </span>
      </Label>
      <div className="relative max-w-[12rem]">
        <Input
          id={id}
          inputMode="decimal"
          value={value}
          aria-required
          aria-invalid={error ? true : undefined}
          aria-describedby={describedBy}
          onChange={(event) => onChange(event.target.value)}
          placeholder="1"
          className="pr-8 font-mono tabular-nums"
        />
        <span
          aria-hidden="true"
          className="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 text-sm text-muted-foreground"
        >
          ×
        </span>
      </div>
      <p id={`${id}-help`} className="text-xs text-muted-foreground">
        {t("groups.billingRatioHelp")}
      </p>
      {error ? <FieldError id={`${id}-error`}>{error}</FieldError> : null}
    </div>
  );
}

function AddToAutoField({
  id,
  checked,
  onChange,
}: {
  id: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="flex items-start gap-3">
      <Checkbox
        id={id}
        className="mt-0.5"
        checked={checked}
        aria-describedby={`${id}-help`}
        onCheckedChange={(next) => onChange(next === true)}
      />
      <div className="grid gap-1.5">
        <Label htmlFor={id} className="leading-5">
          {t("groups.addToAuto")}
        </Label>
        <p id={`${id}-help`} className="text-xs text-muted-foreground">
          {t("groups.addToAutoHelp")}
        </p>
      </div>
    </div>
  );
}

function GroupFormFields({
  formId,
  creating,
  form,
  errors,
  users,
  usersLoading,
  onUpdateField,
}: {
  formId: string;
  creating: boolean;
  form: GroupFormState;
  errors: Partial<Record<GroupFormField, string>>;
  users: User[];
  usersLoading: boolean;
  onUpdateField: <K extends keyof GroupFormState>(
    key: K,
    value: GroupFormState[K],
  ) => void;
}) {
  const { t } = useTranslation();
  const fieldId = (field: GroupFormField) => `${formId}-${field}`;
  const describedBy = (field: GroupFormField, helpId?: string) =>
    [errors[field] ? `${fieldId(field)}-error` : null, helpId]
      .filter(Boolean)
      .join(" ") || undefined;

  return (
    <div className="min-h-0 flex-1 space-y-4 overflow-y-auto scrollbar-gutter-stable px-6 py-4">
      <div className="grid gap-2">
        <Label htmlFor={fieldId("name")}>
          {t("groups.name")}
          <span aria-hidden="true" className="text-error-foreground">
            *
          </span>
        </Label>
        <Input
          id={fieldId("name")}
          value={form.name}
          maxLength={64}
          aria-required
          aria-invalid={errors.name ? true : undefined}
          aria-describedby={describedBy("name")}
          onChange={(event) => onUpdateField("name", event.target.value)}
          placeholder={t("groups.namePlaceholder")}
        />
        {errors.name ? (
          <FieldError id={`${fieldId("name")}-error`}>{errors.name}</FieldError>
        ) : null}
      </div>
      <div className="grid gap-2">
        <Label htmlFor={fieldId("description")}>
          {t("groups.descriptionLabel")}
        </Label>
        <Textarea
          id={fieldId("description")}
          value={form.description}
          maxLength={256}
          rows={2}
          aria-invalid={errors.description ? true : undefined}
          aria-describedby={describedBy(
            "description",
            `${fieldId("description")}-help`,
          )}
          onChange={(event) => onUpdateField("description", event.target.value)}
          placeholder={t("groups.descriptionPlaceholder")}
        />
        <p
          id={`${fieldId("description")}-help`}
          className="text-xs text-muted-foreground"
        >
          {t("groups.descriptionHelp")}
        </p>
        {errors.description ? (
          <FieldError id={`${fieldId("description")}-error`}>
            {errors.description}
          </FieldError>
        ) : null}
      </div>
      <GroupBillingRatioField
        id={fieldId("billing_ratio")}
        value={form.billing_ratio}
        error={errors.billing_ratio}
        describedBy={describedBy(
          "billing_ratio",
          `${fieldId("billing_ratio")}-help`,
        )}
        onChange={(value) => onUpdateField("billing_ratio", value)}
      />
      <SwitchField
        id={`${formId}-user-selectable`}
        label={t("groups.publicGroup")}
        description={t("groups.publicGroupHelp")}
        checked={form.user_selectable}
        onCheckedChange={(checked) => onUpdateField("user_selectable", checked)}
      />
      {!form.user_selectable ? (
        <SectionCard
          title={t("groups.authorizedUsers")}
          description={t("groups.authorizedUsersHelp")}
        >
          <UserMultiSelect
            value={form.authorized_user_ids}
            users={users}
            loading={usersLoading}
            onChange={(ids) => onUpdateField("authorized_user_ids", ids)}
          />
        </SectionCard>
      ) : null}
      {creating ? (
        <AddToAutoField
          id={`${formId}-add-to-auto`}
          checked={form.add_to_auto}
          onChange={(checked) => onUpdateField("add_to_auto", checked)}
        />
      ) : null}
    </div>
  );
}

/** Create / edit group dialog with Public/Private toggle and private-group user authorization. */
export function GroupFormDialog({
  open,
  editTarget,
  form,
  errors,
  dirty,
  saving,
  users,
  usersLoading,
  onOpenChange,
  onUpdateField,
  onSubmit,
}: GroupFormDialogProps) {
  const { t } = useTranslation();
  const formId = useId();

  return (
    <Dialog open={open} onOpenChange={(next) => !saving && onOpenChange(next)}>
      <DialogContent
        dirty={dirty}
        className="max-h-[calc(100dvh-2rem)] overflow-hidden p-0 sm:max-h-[calc(100dvh-3rem)] sm:max-w-xl"
      >
        <form
          noValidate
          className="flex min-h-0 flex-col"
          onSubmit={(event) => {
            event.preventDefault();
            onSubmit();
          }}
        >
          <DialogHeader className="shrink-0 border-b px-6 py-4">
            <DialogTitle>
              {t(editTarget ? "groups.edit" : "groups.create")}
            </DialogTitle>
            <DialogDescription>
              {editTarget ? editTarget.name : t("groups.createDescription")}
            </DialogDescription>
          </DialogHeader>
          <GroupFormFields
            formId={formId}
            creating={editTarget === null}
            form={form}
            errors={errors}
            users={users}
            usersLoading={usersLoading}
            onUpdateField={onUpdateField}
          />
          <DialogFooter className="shrink-0 border-t px-6 py-4">
            <DialogCancel disabled={saving} />
            <Button type="submit" disabled={saving}>
              {saving ? t("common.saving") : t("common.save")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
