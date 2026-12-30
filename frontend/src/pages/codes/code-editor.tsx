import {
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type RefObject,
} from "react";
import type { TFunction } from "i18next";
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
import { FieldError } from "@/components/ui/field";
import { useUnsavedChangesGuard } from "@/hooks/use-unsaved-changes-guard";
import { DashboardApiError } from "@/lib/api";
import {
  createCodes,
  type CodeKind,
  type CodeUpdate,
  type CreateCodes,
  type GrantCode,
} from "@/lib/api-codes";
import { apiErrorMessage } from "@/lib/api-error";
import { SECONDS_PER_DAY } from "@/lib/plan-duration";
import { parseUsdToNano } from "@/lib/recharge";
import { CreatedCodes } from "./code-dialogs";
import { GrantFields, UsageFields, type CodeDraft } from "./code-fields";

interface EditorProps {
  kind: CodeKind;
  item?: GrantCode;
  onSave: (id: string, patch: CodeUpdate) => Promise<unknown>;
  onCreated: () => void;
  onClose: () => void;
}

function initialDraft(kind: CodeKind, item?: GrantCode): CodeDraft {
  const limit = kind === "redemption" ? (item?.max_users ?? 1) : item?.max_uses;
  return {
    credit: "",
    plan: "",
    days: "",
    duration: "custom",
    groups: [],
    limit: String(limit ?? ""),
    count: "1",
    code: "",
    note: item?.note ?? "",
    expiry: item?.expires_at ?? "",
  };
}

function editableFields(
  kind: CodeKind,
  form: CodeDraft,
  original?: CodeDraft,
): CodeUpdate {
  const patch: CodeUpdate = {};
  if (original) {
    if (original.limit !== form.limit) {
      if (kind === "invite")
        patch.max_uses = form.limit ? Number(form.limit) : null;
      else patch.max_users = Number(form.limit);
    }
    if (original.expiry !== form.expiry) patch.expires_at = form.expiry || null;
    if (original.note !== form.note) patch.note = form.note.trim();
    return patch;
  }
  if (kind === "invite") {
    if (form.limit) patch.max_uses = Number(form.limit);
  } else {
    patch.max_users = Number(form.limit);
  }
  if (form.expiry) patch.expires_at = form.expiry;
  const note = form.note.trim();
  if (note) patch.note = note;
  return patch;
}

function hasPositiveCredit(form: CodeDraft, item?: GrantCode): boolean {
  if (item) return item.credit_nano_usd !== "0";
  const credit = form.credit.trim();
  return !!credit && !/^0+(?:\.0{0,9})?$/.test(credit);
}

function validateCodeDraft(
  kind: CodeKind,
  form: CodeDraft,
  original: CodeDraft,
  t: TFunction,
  item?: GrantCode,
): { field: string; message: string } | null {
  const credit = form.credit.trim();
  const hasCredit = hasPositiveCredit(form, item);
  if (!item && hasCredit && !parseUsdToNano(credit)) {
    return { field: "credit_usd", message: t("codes.invalidCredit") };
  }
  if (!item && kind === "redemption" && !hasCredit && !form.plan) {
    return { field: "credit_usd", message: t("codes.grantRequired") };
  }
  if (
    !item &&
    form.plan &&
    form.duration === "custom" &&
    !/^[1-9]\d*$/.test(form.days.trim())
  ) {
    return {
      field: "plan_duration_seconds",
      message: t("codes.invalidDuration"),
    };
  }
  const custom = form.code.trim();
  if (custom && !/^[A-Za-z0-9_-]{8,64}$/.test(custom)) {
    return { field: "code", message: t("codes.customHint") };
  }
  if (
    form.expiry !== original.expiry &&
    form.expiry &&
    Date.parse(form.expiry) <= Date.now()
  ) {
    return { field: "expires_at", message: t("codes.futureExpiry") };
  }
  return null;
}

function buildCreatePayload(kind: CodeKind, form: CodeDraft): CreateCodes {
  const credit = form.credit.trim();
  return {
    ...editableFields(kind, form),
    count: Number(form.count),
    code: form.code.trim() || undefined,
    credit_usd: hasPositiveCredit(form) ? credit : undefined,
    group_ids: kind === "invite" ? form.groups : undefined,
    plan_id: form.plan || undefined,
    plan_duration_seconds: form.plan
      ? form.duration === "custom"
        ? Number(form.days) * SECONDS_PER_DAY
        : Number(form.duration)
      : undefined,
  };
}

function CodeEditorForm({
  formRef,
  kind,
  item,
  form,
  state,
  onUpdate,
  onSubmit,
}: {
  formRef: RefObject<HTMLFormElement | null>;
  kind: CodeKind;
  item?: GrantCode;
  form: CodeDraft;
  state: {
    dirty: boolean;
    pending: boolean;
    hasGrant: boolean;
    error: string;
  };
  onUpdate: (changes: Partial<CodeDraft>) => void;
  onSubmit: (event: FormEvent<HTMLFormElement>) => void;
}) {
  const { t } = useTranslation();
  const { dirty, pending, hasGrant, error } = state;
  return (
    <form
      ref={formRef}
      className="flex min-h-0 flex-col gap-4"
      onSubmit={onSubmit}
    >
      <DialogHeader className="shrink-0">
        <DialogTitle>
          {t(item ? "codes.edit" : `codes.new.${kind}`)}
        </DialogTitle>
        <DialogDescription className={item ? "break-all font-mono" : undefined}>
          {item ? item.code : t(`codes.purpose.${kind}`)}
        </DialogDescription>
      </DialogHeader>
      <div className="min-h-0 overflow-y-auto overscroll-contain p-1 scrollbar-gutter-stable">
        <fieldset disabled={pending} className="flex min-w-0 flex-col gap-4">
          {!item && <GrantFields kind={kind} form={form} update={onUpdate} />}
          <UsageFields
            kind={kind}
            form={form}
            update={onUpdate}
            item={item}
            hasGrant={hasGrant}
            pending={pending}
          />
        </fieldset>
      </div>
      <FieldError>{error}</FieldError>
      <DialogFooter className="shrink-0 p-1.5 max-sm:flex-row max-sm:justify-end">
        <DialogCancel disabled={pending} />
        <Button type="submit" disabled={pending || (!!item && !dirty)}>
          {t(
            pending ? "common.saving" : item ? "common.save" : "common.create",
          )}
        </Button>
      </DialogFooter>
    </form>
  );
}

export function CodeEditor({
  kind,
  item,
  onSave,
  onCreated,
  onClose,
}: EditorProps) {
  const { t } = useTranslation();
  const [original] = useState(() => initialDraft(kind, item));
  const [form, setForm] = useState(original);
  const formRef = useRef<HTMLFormElement>(null);
  const [invalidField, setInvalidField] = useState("");
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const [codes, setCodes] = useState<string[]>();
  const dirty =
    !codes &&
    (form.limit !== original.limit ||
      form.expiry !== original.expiry ||
      form.note !== original.note ||
      form.count !== original.count ||
      form.groups.length > 0 ||
      !!form.credit ||
      !!form.plan ||
      !!form.code);
  const leaveGuard = useUnsavedChangesGuard(dirty);
  const hasGrant =
    hasPositiveCredit(form, item) || Boolean(item?.plan_id || form.plan);
  const update = (changes: Partial<CodeDraft>) => {
    setForm((draft) => ({ ...draft, ...changes }));
    setError("");
    setInvalidField("");
  };

  useEffect(() => {
    if (pending || !invalidField) return;
    const input = formRef.current?.elements.namedItem(invalidField);
    if (input instanceof HTMLElement) input.focus();
  }, [invalidField, pending]);

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (pending || (item && !dirty)) return;
    const problem = validateCodeDraft(kind, form, original, t, item);
    if (problem) {
      setError(problem.message);
      setInvalidField(problem.field);
      return;
    }
    setPending(true);
    setError("");
    try {
      if (item) {
        await onSave(item.id, editableFields(kind, form, original));
        onClose();
      } else {
        const created = await createCodes(kind, buildCreatePayload(kind, form));
        setCodes(created.map(({ code }) => code));
        onCreated();
      }
    } catch (err) {
      if (
        err instanceof DashboardApiError &&
        (err.code === "plan_not_available" || err.param === "plan_id")
      ) {
        setError(
          t(item ? "codes.cannotReactivate" : "codes.chooseAnotherPlan"),
        );
      } else if (err instanceof DashboardApiError && err.param) {
        setError(apiErrorMessage(err, t));
        setInvalidField(err.param);
      } else {
        setError(apiErrorMessage(err, t));
      }
    } finally {
      setPending(false);
    }
  };

  return (
    <>
      {leaveGuard}
      <Dialog
        open
        onOpenChange={(open) => {
          if (!open && !pending) onClose();
        }}
      >
        <DialogContent
          className="max-w-xl p-4 sm:p-6"
          dirty={dirty && !pending}
        >
          {codes ? (
            <CreatedCodes kind={kind} codes={codes} onClose={onClose} />
          ) : (
            <CodeEditorForm
              formRef={formRef}
              kind={kind}
              item={item}
              form={form}
              state={{ dirty, pending, hasGrant, error }}
              onUpdate={update}
              onSubmit={submit}
            />
          )}
        </DialogContent>
      </Dialog>
    </>
  );
}
