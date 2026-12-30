import { useState, type FormEvent } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { useAuth } from "@/hooks/use-auth";
import { DashboardApiError, type UpdateUserInput, type User } from "@/lib/api";
import { apiErrorMessage, apiErrorParam, toastApiError } from "@/lib/api-error";
import {
  formatNanoUsd,
  formatUsdDecimal,
  usdDecimalToNano,
} from "@/lib/exact-decimal";
import {
  createUserOptimistic,
  updateUserOptimistic,
  useDashboardGroups,
} from "@/lib/swr";

const USERNAME_PATTERN = /^[A-Za-z0-9_]{3,22}$/;
const MIN_PASSWORD_LENGTH = 8;
/** Mirrors the server's `balance_note` limit (A8). */
const MAX_BALANCE_NOTE_CHARS = 200;

export interface UserForm {
  username: string;
  password: string;
  disableTwoFactor: boolean;
  role: User["role"];
  email: string;
  emailVerified: boolean;
  includePublicGroups: boolean;
  groupIds: string[];
  balanceMode: "set" | "add";
  balanceUsd: string;
  balanceAddUsd: string;
  balanceUnlimited: boolean;
  balanceNote: string;
}

export const EMPTY_USER_FORM: UserForm = {
  username: "",
  password: "",
  disableTwoFactor: false,
  role: "user",
  email: "",
  emailVerified: false,
  includePublicGroups: true,
  groupIds: [],
  balanceMode: "set",
  balanceUsd: "0",
  balanceAddUsd: "",
  balanceUnlimited: false,
  balanceNote: "",
};

export type UserFormField =
  "username" | "password" | "email" | "balance" | "balanceNote";
export type UserFormErrors = Partial<Record<UserFormField, string>>;

export const USER_FIELD_ORDER: readonly UserFormField[] = [
  "username",
  "password",
  "email",
  "balance",
  "balanceNote",
];

const USER_FIELD_BY_PARAM: Record<string, UserFormField> = {
  username: "username",
  password: "password",
  email: "email",
  email_verified: "email",
  balance: "balance",
  balance_note: "balanceNote",
};

export function userFieldElementId(
  field: UserFormField,
  form: UserForm,
): string {
  if (field === "balance") {
    return form.balanceMode === "set" ? "user-balance" : "user-balance-add";
  }
  return {
    username: "user-username",
    password: "user-password",
    email: "user-email",
    balanceNote: "user-balance-note",
  }[field];
}

export type UserDialogTarget =
  { mode: "create" } | { mode: "edit"; user: User };

export function draftFromTarget(target: UserDialogTarget | null): UserForm {
  if (target?.mode !== "edit") return EMPTY_USER_FORM;
  return {
    ...EMPTY_USER_FORM,
    username: target.user.username,
    role: target.user.role,
    email: target.user.email ?? "",
    emailVerified: target.user.email_verified,
    includePublicGroups: target.user.include_public_groups,
    groupIds: target.user.group_ids ?? [],
    balanceUsd: target.user.balance_usd,
    balanceUnlimited: target.user.balance_unlimited,
  };
}

export function validateUserForm(
  form: UserForm,
  isEdit: boolean,
  editUser: User | null,
  setNano: bigint | null,
  addNano: bigint | null,
  t: (key: string, opts?: Record<string, unknown>) => string,
): UserFormErrors {
  const next: UserFormErrors = {};
  const username = form.username.trim();
  if (
    (!isEdit || username !== editUser?.username) &&
    !USERNAME_PATTERN.test(username)
  ) {
    next.username = t("apiErrors.invalid_username");
  }
  if (
    (!isEdit || form.password) &&
    form.password.length < MIN_PASSWORD_LENGTH
  ) {
    next.password = t("apiErrors.invalid_password");
  }
  if (isEdit && !form.balanceUnlimited) {
    if (form.balanceMode === "set" && setNano === null) {
      next.balance = t("users.balanceInvalid");
    }
    if (
      form.balanceMode === "add" &&
      form.balanceAddUsd.trim() &&
      addNano === null
    ) {
      next.balance = t("users.balanceInvalid");
    }
    if (form.balanceNote.trim().length > MAX_BALANCE_NOTE_CHARS) {
      next.balanceNote = t("users.balanceNoteTooLong", {
        max: MAX_BALANCE_NOTE_CHARS,
      });
    }
  }
  return next;
}

function sameIdSet(left: readonly string[], right: readonly string[]): boolean {
  if (left.length !== right.length) return false;
  const set = new Set(left);
  return right.every((id) => set.has(id));
}

export function buildUserUpdate(
  user: User,
  form: UserForm,
  canDisableTwoFactor: boolean,
  currentNano: bigint,
  expectedNano: string,
  setNano: bigint | null,
  addNano: bigint | null,
): UpdateUserInput {
  const updates: UpdateUserInput = {};
  const username = form.username.trim();
  if (username !== user.username) updates.username = username;
  if (form.password) updates.password = form.password;
  if (canDisableTwoFactor && form.disableTwoFactor)
    updates.disable_two_factor = true;
  if (form.role !== user.role) updates.role = form.role;
  const email = form.email.trim() || null;
  if (email !== (user.email ?? null)) updates.email = email;
  if (
    email &&
    form.emailVerified !== (updates.email === undefined && user.email_verified)
  ) {
    updates.email_verified = form.emailVerified;
  }
  if (form.includePublicGroups !== user.include_public_groups) {
    updates.include_public_groups = form.includePublicGroups;
  }
  if (!sameIdSet(form.groupIds, user.group_ids ?? [])) {
    updates.group_ids = form.groupIds;
  }
  if (form.balanceUnlimited !== user.balance_unlimited) {
    updates.balance_unlimited = form.balanceUnlimited;
  }
  if (!form.balanceUnlimited) {
    if (
      form.balanceMode === "set" &&
      setNano !== null &&
      setNano !== currentNano
    ) {
      updates.balance_nano_usd = setNano.toString();
      updates.expected_balance_nano_usd = expectedNano;
    } else if (
      form.balanceMode === "add" &&
      addNano !== null &&
      addNano !== 0n
    ) {
      updates.balance_delta_nano_usd = addNano.toString();
    }
    if (
      (updates.balance_nano_usd !== undefined ||
        updates.balance_delta_nano_usd !== undefined) &&
      form.balanceNote.trim()
    ) {
      updates.balance_note = form.balanceNote.trim();
    }
  }
  return updates;
}

export async function submitUserForm(ctx: {
  target: UserDialogTarget;
  form: UserForm;
  users: User[];
  canDisableTwoFactor: boolean;
  currentNano: bigint;
  expectedNano: string;
  setNano: bigint | null;
  addNano: bigint | null;
  reloadUsers: () => Promise<User[] | undefined>;
  setExpectedNano: (nano: string) => void;
  showErrors: (errors: UserFormErrors) => void;
  onSuccess: () => void;
  t: TFunction;
}) {
  const {
    target,
    form,
    users,
    canDisableTwoFactor,
    currentNano,
    expectedNano,
    setNano,
    addNano,
    t,
  } = ctx;
  const isEdit = target.mode === "edit";
  const editUser = isEdit ? target.user : null;
  try {
    if (!isEdit) {
      await createUserOptimistic(
        form.username.trim(),
        form.password,
        form.role,
        form.includePublicGroups,
        form.groupIds,
        users,
      );
      toast.success(t("users.createSuccess"));
    } else {
      const updates = buildUserUpdate(
        target.user,
        form,
        canDisableTwoFactor,
        currentNano,
        expectedNano,
        setNano,
        addNano,
      );
      await updateUserOptimistic(target.user.id, updates, users);
      toast.success(t("users.updateSuccess"));
    }
    ctx.onSuccess();
  } catch (error) {
    if (
      isEdit &&
      error instanceof DashboardApiError &&
      error.code === "balance_changed"
    ) {
      const fresh = (await ctx.reloadUsers())?.find(
        (candidate) => candidate.id === editUser?.id,
      );
      if (fresh) ctx.setExpectedNano(fresh.balance_nano_usd);
      ctx.showErrors({
        balance: t("users.balanceChanged", {
          amount: fresh
            ? formatUsdDecimal(fresh.balance_usd, 2)
            : formatNanoUsd(expectedNano, 2),
        }),
      });
      return;
    }
    const field = USER_FIELD_BY_PARAM[apiErrorParam(error) ?? ""];
    if (field) ctx.showErrors({ [field]: apiErrorMessage(error, t) });
    else
      toastApiError(
        error,
        t,
        t(isEdit ? "users.failedUpdate" : "users.failedCreate"),
      );
  }
}

export function useUserFormController({
  target,
  onClose,
  users,
  reloadUsers,
}: {
  target: UserDialogTarget | null;
  onClose: () => void;
  users: User[];
  reloadUsers: () => Promise<User[] | undefined>;
}) {
  const { t } = useTranslation();
  const { user: currentUser } = useAuth();
  const { data: groups = [], isLoading: groupsLoading } = useDashboardGroups();
  const [form, setForm] = useState<UserForm>(EMPTY_USER_FORM);
  const [initialForm, setInitialForm] = useState<UserForm>(EMPTY_USER_FORM);
  const [expectedNano, setExpectedNano] = useState("0");
  const [errors, setErrors] = useState<UserFormErrors>({});
  const [saving, setSaving] = useState(false);
  const [openedFor, setOpenedFor] = useState<UserDialogTarget | null>(null);

  if (target !== openedFor) {
    setOpenedFor(target);
    const next = draftFromTarget(target);
    setForm(next);
    setInitialForm(next);
    setExpectedNano(
      target?.mode === "edit" ? target.user.balance_nano_usd : "0",
    );
    setErrors({});
  }

  const isEdit = target?.mode === "edit";
  const editUser = isEdit ? target.user : null;
  const canDisableTwoFactor = Boolean(
    editUser?.two_factor_enabled &&
    editUser.id !== currentUser?.id &&
    (currentUser?.role === "super_admin" ||
      (currentUser?.role === "admin" && editUser.role === "user")),
  );
  const canChooseRole =
    currentUser?.role === "super_admin" &&
    (!isEdit || editUser?.role !== "super_admin");
  const dirty = JSON.stringify(form) !== JSON.stringify(initialForm);
  const currentNano = BigInt(expectedNano);
  const addNano = usdDecimalToNano(form.balanceAddUsd, true);
  const setNano = usdDecimalToNano(form.balanceUsd, true);

  const patch = (next: Partial<UserForm>, clear: UserFormField[] = []) => {
    setForm((prev) => {
      if (next.email === undefined || next.email.trim() === prev.email.trim())
        return { ...prev, ...next };
      const emailVerified =
        next.email.trim() === initialForm.email && initialForm.emailVerified;
      return { ...prev, ...next, emailVerified };
    });
    if (clear.length > 0) {
      setErrors((prev) => {
        const copy = { ...prev };
        for (const field of clear) delete copy[field];
        return copy;
      });
    }
  };

  const showErrors = (next: UserFormErrors) => {
    setErrors(next);
    const first = USER_FIELD_ORDER.find((field) => next[field]);
    if (first)
      document.getElementById(userFieldElementId(first, form))?.focus();
  };

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!target) return;
    const next = validateUserForm(form, isEdit, editUser, setNano, addNano, t);
    if (Object.keys(next).length > 0) return showErrors(next);
    setErrors({});
    setSaving(true);
    try {
      await submitUserForm({
        target,
        form,
        users,
        canDisableTwoFactor,
        currentNano,
        expectedNano,
        setNano,
        addNano,
        reloadUsers,
        setExpectedNano,
        showErrors,
        onSuccess: onClose,
        t,
      });
    } finally {
      setSaving(false);
    }
  };

  return {
    form,
    errors,
    saving,
    isEdit,
    editUser,
    canDisableTwoFactor,
    canChooseRole,
    dirty,
    groups,
    groupsLoading,
    currentNano,
    setNano,
    addNano,
    patch,
    handleSubmit,
  };
}
