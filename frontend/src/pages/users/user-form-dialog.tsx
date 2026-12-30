import { useTranslation } from "react-i18next";
import { GroupMultiSelect } from "@/components/groups/GroupPicker";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogCancel,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { FieldDescription, FieldError } from "@/components/ui/field";
import { SectionCard, SwitchField } from "@/components/ui/form-cards";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { Textarea } from "@/components/ui/textarea";
import type { Group, User } from "@/lib/api";
import { usePublicSettings } from "@/lib/swr";
import { formatNanoUsd } from "@/lib/exact-decimal";
import {
  useUserFormController,
  type UserDialogTarget,
  type UserForm,
  type UserFormErrors,
  type UserFormField,
} from "./user-form-state";

const ROLE_OPTIONS = ["user", "admin"] as const;
const BALANCE_MODES = ["set", "add"] as const;

export type { UserDialogTarget };

function UserBalanceSection({
  form,
  errors,
  currentNano,
  setNano,
  addNano,
  patch,
}: {
  form: UserForm;
  errors: UserFormErrors;
  currentNano: bigint;
  setNano: bigint | null;
  addNano: bigint | null;
  patch: (next: Partial<UserForm>, clear?: UserFormField[]) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="space-y-3">
      <SwitchField
        id="user-balance-unlimited"
        label={t("users.unlimited")}
        description={t("users.unlimitedHelp")}
        checked={form.balanceUnlimited}
        onCheckedChange={(balanceUnlimited) => patch({ balanceUnlimited })}
      />
      {!form.balanceUnlimited ? (
        <SectionCard
          title={t("users.balance")}
          description={t("users.balanceCurrentHint", {
            amount: formatNanoUsd(currentNano, 2),
          })}
          control={
            <SegmentedControl
              value={form.balanceMode}
              options={BALANCE_MODES}
              ariaLabel={t("users.balance")}
              onChange={(balanceMode) => patch({ balanceMode }, ["balance"])}
              label={(mode) =>
                t(mode === "set" ? "users.balanceSet" : "users.balanceAdd")
              }
            />
          }
        >
          <div className="space-y-3">
            {form.balanceMode === "set" ? (
              <div className="space-y-1.5">
                <Input
                  id="user-balance"
                  inputMode="decimal"
                  value={form.balanceUsd}
                  onChange={(event) =>
                    patch({ balanceUsd: event.target.value }, ["balance"])
                  }
                  aria-invalid={errors.balance ? true : undefined}
                />
                {setNano !== null && setNano !== currentNano ? (
                  <FieldDescription>
                    <span className="font-medium text-foreground">
                      → {formatNanoUsd(setNano, 2)}
                    </span>
                  </FieldDescription>
                ) : null}
              </div>
            ) : (
              <div className="space-y-1.5">
                <Input
                  id="user-balance-add"
                  inputMode="decimal"
                  value={form.balanceAddUsd}
                  placeholder="10.00"
                  onChange={(event) =>
                    patch({ balanceAddUsd: event.target.value }, ["balance"])
                  }
                  aria-invalid={errors.balance ? true : undefined}
                />
                {addNano !== null && addNano !== 0n ? (
                  <FieldDescription>
                    <span className="font-medium text-foreground">
                      → {formatNanoUsd(currentNano + addNano, 2)}
                    </span>
                  </FieldDescription>
                ) : null}
              </div>
            )}
            {errors.balance ? <FieldError>{errors.balance}</FieldError> : null}
            <div className="space-y-1.5">
              <Label htmlFor="user-balance-note">
                {t("users.balanceNote")}
              </Label>
              <Textarea
                id="user-balance-note"
                rows={2}
                value={form.balanceNote}
                aria-invalid={errors.balanceNote ? true : undefined}
                onChange={(event) =>
                  patch({ balanceNote: event.target.value }, ["balanceNote"])
                }
                placeholder={t("users.balanceNotePlaceholder")}
              />
              {errors.balanceNote ? (
                <FieldError>{errors.balanceNote}</FieldError>
              ) : null}
            </div>
          </div>
        </SectionCard>
      ) : null}
    </div>
  );
}

function UserGroupAccessSection({
  form,
  groups,
  groupsLoading,
  patch,
}: {
  form: UserForm;
  groups: Group[];
  groupsLoading: boolean;
  patch: (next: Partial<UserForm>, clear?: UserFormField[]) => void;
}) {
  const { t } = useTranslation();
  const isAdminRole = form.role === "admin" || form.role === "super_admin";
  const privateGroups = groups.filter((group) => !group.user_selectable);

  if (isAdminRole) {
    return (
      <SectionCard
        title={t("users.groupAccess")}
        description={t("users.groupAccessAdminHint")}
      />
    );
  }

  return (
    <SectionCard
      title={t("users.groupAccess")}
      description={t("users.groupAccessHelp")}
    >
      <div className="space-y-3">
        <SwitchField
          id="user-include-public-groups"
          label={t("users.includePublicGroups")}
          description={t("users.includePublicGroupsHelp")}
          checked={form.includePublicGroups}
          onCheckedChange={(includePublicGroups) =>
            patch({ includePublicGroups })
          }
        />
        <div className="space-y-1.5">
          <Label>{t("users.privateGroups")}</Label>
          {privateGroups.length > 0 || form.groupIds.length > 0 ? (
            <GroupMultiSelect
              value={form.groupIds}
              groups={groups}
              loading={groupsLoading}
              optionFilter={(group) => !group.user_selectable}
              onChange={(groupIds) => patch({ groupIds })}
            />
          ) : (
            <p className="text-xs text-muted-foreground">
              {t("users.noPrivateGroups")}
            </p>
          )}
          <FieldDescription>{t("users.privateGroupsHelp")}</FieldDescription>
        </div>
      </div>
    </SectionCard>
  );
}

function UserEmailField({
  form,
  errors,
  patch,
}: Pick<
  ReturnType<typeof useUserFormController>,
  "form" | "errors" | "patch"
>) {
  const { t } = useTranslation();
  const { data: settings } = usePublicSettings();
  return (
    <div className="space-y-2">
      <Label htmlFor="user-email">{t("userSettings.email")}</Label>
      <Input
        id="user-email"
        type="email"
        autoComplete="off"
        value={form.email}
        onChange={(event) => patch({ email: event.target.value }, ["email"])}
        aria-invalid={!!errors.email}
      />
      {errors.email && <FieldError>{errors.email}</FieldError>}
      {settings?.email_enabled && form.email.trim() ? (
        <SwitchField
          id="user-email-verified"
          label={t("mail.addressVerified")}
          description={t("mail.adminVerifyHint")}
          checked={form.emailVerified}
          onCheckedChange={(emailVerified) =>
            patch({ emailVerified }, ["email"])
          }
        />
      ) : (
        <FieldDescription>
          {t("userSettings.emailDescription")}
        </FieldDescription>
      )}
    </div>
  );
}

function UserFormFields({
  isEdit,
  form,
  errors,
  canChooseRole,
  canDisableTwoFactor,
  groups,
  groupsLoading,
  currentNano,
  setNano,
  addNano,
  patch,
}: {
  isEdit: boolean;
  form: UserForm;
  errors: UserFormErrors;
  canChooseRole: boolean;
  canDisableTwoFactor: boolean;
  groups: Group[];
  groupsLoading: boolean;
  currentNano: bigint;
  setNano: bigint | null;
  addNano: bigint | null;
  patch: (next: Partial<UserForm>, clear?: UserFormField[]) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="space-y-4">
      <div className="space-y-1.5">
        <Label htmlFor="user-username">{t("auth.username")}</Label>
        <Input
          id="user-username"
          value={form.username}
          onChange={(event) =>
            patch({ username: event.target.value }, ["username"])
          }
          aria-invalid={errors.username ? true : undefined}
        />
        {errors.username ? <FieldError>{errors.username}</FieldError> : null}
      </div>
      <div className="space-y-1.5">
        <Label htmlFor="user-password">
          {t(isEdit ? "users.newPassword" : "auth.password")}
        </Label>
        <Input
          id="user-password"
          type="password"
          value={form.password}
          onChange={(event) =>
            patch({ password: event.target.value }, ["password"])
          }
          aria-invalid={errors.password ? true : undefined}
        />
        {errors.password ? <FieldError>{errors.password}</FieldError> : null}
      </div>
      {isEdit && <UserEmailField form={form} errors={errors} patch={patch} />}
      {canChooseRole ? (
        <SectionCard
          title={t("users.role")}
          control={
            <SegmentedControl
              value={form.role === "admin" ? "admin" : "user"}
              options={ROLE_OPTIONS}
              ariaLabel={t("users.role")}
              onChange={(role) => patch({ role })}
              label={(role) => t(`roles.${role}`)}
            />
          }
        />
      ) : null}
      <UserGroupAccessSection
        form={form}
        groups={groups}
        groupsLoading={groupsLoading}
        patch={patch}
      />
      {canDisableTwoFactor ? (
        <SwitchField
          id="user-disable-2fa"
          label={t("twoFactor.disable")}
          description={
            form.disableTwoFactor ? t("twoFactor.adminEffect") : undefined
          }
          checked={form.disableTwoFactor}
          onCheckedChange={(disableTwoFactor) => patch({ disableTwoFactor })}
        />
      ) : null}
      {isEdit ? (
        <UserBalanceSection
          form={form}
          errors={errors}
          currentNano={currentNano}
          setNano={setNano}
          addNano={addNano}
          patch={patch}
        />
      ) : null}
    </div>
  );
}

interface UserFormDialogProps {
  target: UserDialogTarget | null;
  onClose: () => void;
  users: User[];
  reloadUsers: () => Promise<User[] | undefined>;
}

/** Create and edit user dialog aligned with shared form-card primitives. */
export function UserFormDialog(props: UserFormDialogProps) {
  const { t } = useTranslation();
  const state = useUserFormController(props);

  return (
    <Dialog
      open={props.target !== null}
      onOpenChange={(open) => !open && props.onClose()}
    >
      <DialogContent
        aria-describedby={undefined}
        dirty={state.dirty}
        className="max-h-[calc(100dvh-2rem)] overflow-hidden p-0 sm:max-h-[calc(100dvh-3rem)] sm:max-w-xl"
      >
        <form
          noValidate
          onSubmit={(event) => void state.handleSubmit(event)}
          className="flex min-h-0 flex-col"
        >
          <DialogHeader className="shrink-0 border-b px-6 py-4">
            <DialogTitle className="[overflow-wrap:anywhere]">
              {t(state.isEdit ? "users.editUser" : "users.createUser")}
              {state.editUser ? (
                <span className="font-normal text-muted-foreground">
                  {" "}
                  · {state.editUser.username}
                </span>
              ) : null}
            </DialogTitle>
          </DialogHeader>
          {/* `relative` holds the hidden inputs of switches, which would make the dialog itself scroll. */}
          <div className="relative min-h-0 flex-1 overflow-y-auto scrollbar-gutter-stable px-6 py-4">
            <UserFormFields
              isEdit={state.isEdit}
              form={state.form}
              errors={state.errors}
              canChooseRole={state.canChooseRole}
              canDisableTwoFactor={state.canDisableTwoFactor}
              groups={state.groups}
              groupsLoading={state.groupsLoading}
              currentNano={state.currentNano}
              setNano={state.setNano}
              addNano={state.addNano}
              patch={state.patch}
            />
          </div>
          <DialogFooter className="shrink-0 border-t px-6 py-4">
            <DialogCancel />
            <Button
              type="submit"
              variant={state.form.disableTwoFactor ? "destructive" : "default"}
              disabled={state.saving || (state.isEdit && !state.dirty)}
            >
              {state.isEdit
                ? t(state.saving ? "common.saving" : "common.save")
                : t(state.saving ? "common.creating" : "common.create")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
