import { useMemo, useState } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { ModelMetadataRecord } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import {
  MEDIA,
  isSameSheet,
  officialSheet,
  type Medium,
  type ModelPriceRecord,
  type PriceSheet,
  type SaveModelPriceInput,
} from "@/lib/price-sheet";
import {
  saveModelPriceOptimistic,
  upsertModelMetadataOptimistic,
  useModelMetadata,
} from "@/lib/swr";
import { isIrrelevant, readTerms } from "./price-conditions";
import {
  SIDES,
  activePrices,
  isEditable,
  readSheet,
  writeSheet,
  type Amounts,
  type PriceForm,
  type Side,
} from "./price-form";
import type { Errors } from "./RateFields";
import {
  FIRST_PARTY,
  isValidUsdDecimal,
  type PricingEditorTarget,
} from "./shared";

const FACTOR = /^\d{1,4}(\.\d{1,20})?$/;
export const LIMITS = [
  "maxTokens",
  "maxInputTokens",
  "maxOutputTokens",
] as const;
export type Limits = Record<"mode" | (typeof LIMITS)[number], string>;

function limitsOf(record: ModelMetadataRecord | undefined): Limits {
  // Catalogs write 0 for a model without a limit, such as one for images.
  const text = (limit: number | null | undefined) =>
    limit ? String(limit) : "";
  return {
    mode: record?.mode ?? "",
    maxTokens: text(record?.max_tokens),
    maxInputTokens: text(record?.max_input_tokens),
    maxOutputTokens: text(record?.max_output_tokens),
  };
}

function validatePrices(form: PriceForm, t: TFunction): Errors {
  const errors: Errors = {};
  const check = (
    key: string,
    value: string | undefined,
    isRequired = false,
  ) => {
    if (!value?.trim()) {
      if (isRequired) errors[key] = t("modelPricing.errorRequired");
    } else if (!isValidUsdDecimal(value))
      errors[key] = t("modelPricing.errorInvalidDecimal");
  };
  const checkAll = (prefix: string, amounts: Amounts = {}) => {
    for (const [path, value] of Object.entries(amounts))
      check(prefix + path, value);
  };
  if (form.mode === "per_request") {
    check("per-request", form.perRequest, true);
    return errors;
  }
  const { media, rules } = activePrices(form);
  const hasPrice = (medium: Medium, side: Side) =>
    !!media[medium]?.[`${side}.price`]?.trim();
  const isUsed = (amounts: Amounts = {}, side: Side) =>
    Object.entries(amounts).some(
      ([path, value]) => path.startsWith(side) && value.trim(),
    );
  for (const medium of MEDIA) {
    checkAll(`${medium}.`, media[medium]);
    // A price for the cache or for reasoning needs the main price next to it.
    for (const side of SIDES)
      if (isUsed(media[medium], side) && !hasPrice(medium, side))
        errors[`${medium}.${side}.price`] = t("modelPricing.errorRequired");
  }
  if (form.mode === "per_image")
    check("image.output.price", form.pictures["output.price"], true);
  else {
    check("text.input.price", media.text?.["input.price"], true);
    check("search", form.search);
  }
  for (const rule of rules) {
    if (isIrrelevant(rule.when)) continue;
    const key = `rule-${rule.id}`;
    const { context, hours } = readTerms(rule.when);
    if (context?.tokens === 0)
      errors[`${key}.context`] = t("modelPricing.errorTokenLimit");
    if (hours && hours.from === hours.to)
      errors[`${key}.hours`] = t("modelPricing.errorHours");
    if (rule.search !== undefined) check(`${key}.search`, rule.search);
    else if (rule.kind === "factors") {
      for (const [path, value] of Object.entries(rule.factors))
        if (!FACTOR.test(value.trim()))
          errors[`${key}.factor.${path}`] = t("modelPricing.errorFactor");
    } else {
      for (const medium of MEDIA) {
        checkAll(`${key}.${medium}.`, rule.prices[medium]);
        for (const side of SIDES)
          if (isUsed(rule.prices[medium], side) && !hasPrice(medium, side))
            errors[`${key}.${medium}.${side}.price`] = t(
              "modelPricing.errorNoBase",
            );
      }
      const amounts = MEDIA.flatMap((medium) =>
        Object.values(rule.prices[medium] ?? {}),
      );
      if (!amounts.some((amount) => amount.trim()))
        errors[key] = t("modelPricing.errorEmptyRule");
    }
  }
  return errors;
}

/** Null when the text is no JSON object. */
function parseSheet(text: string): PriceSheet | null {
  try {
    const sheet: unknown = JSON.parse(text);
    return sheet && typeof sheet === "object" && !Array.isArray(sheet)
      ? sheet
      : null;
  } catch {
    return null;
  }
}

const printSheet = (sheet: PriceSheet) => JSON.stringify(sheet, null, 2);

function initialForm(record: ModelPriceRecord | null): PriceForm {
  if (record?.custom) return readSheet(record.custom);
  return readSheet(record?.official ?? null, record?.source === FIRST_PARTY);
}

function initialText(record: ModelPriceRecord | null): string | null {
  const sheet = record?.custom ?? record?.official;
  return sheet && !isEditable(sheet) ? printSheet(sheet) : null;
}

function limitErrors(limits: Limits, t: TFunction): Errors {
  const wrong = LIMITS.filter((name) => {
    const text = limits[name].trim();
    return text && !/^[1-9]\d*$/.test(text);
  });
  return Object.fromEntries(
    wrong.map((name) => [`limit-${name}`, t("modelPricing.errorTokenLimit")]),
  );
}

function saveLimits(
  id: string,
  limits: Limits,
  metadata: ModelMetadataRecord[],
  t: TFunction,
) {
  const number = (name: (typeof LIMITS)[number]) =>
    Number(limits[name]) || null;
  return upsertModelMetadataOptimistic(
    id,
    {
      mode: limits.mode.trim() || null,
      max_tokens: number("maxTokens"),
      max_input_tokens: number("maxInputTokens"),
      max_output_tokens: number("maxOutputTokens"),
    },
    metadata,
    (error) => toastApiError(error, t, t("modelPricing.metadataSaveFailed")),
  );
}

/** The prices of one model as the operator edits them, in the form or as text. */
function usePriceDraft(record: ModelPriceRecord | null) {
  const { t } = useTranslation();
  const [form, setForm] = useState(() => initialForm(record));
  /** The sheet as text while the operator edits it that way. */
  const [json, setText] = useState(() => initialText(record));
  const [errors, setErrors] = useState<Errors>({});
  const sheet = json === null ? writeSheet(form) : parseSheet(json);
  const [initial] = useState(sheet);
  const official = record && officialSheet(record);
  const isMaker = record?.source === FIRST_PARTY;
  const officialForm = useMemo(
    () => (official ? readSheet(official, isMaker) : null),
    [official, isMaker],
  );

  const clearErrors = () => {
    if (Object.keys(errors).length) setErrors({});
  };
  const update = (next: PriceForm) => {
    setForm(next);
    clearErrors();
  };
  const setJson = (next: string | null) => {
    setText(next);
    clearErrors();
  };
  /** Shows any sheet, as text if the form has no fields for it. */
  const show = (next: PriceSheet, isFirstParty = false) => {
    if (isEditable(next)) {
      setJson(null);
      update(readSheet(next, isFirstParty));
    } else setJson(printSheet(next));
  };
  const validate = (): Errors => {
    if (json === null) return validatePrices(form, t);
    return sheet ? {} : { json: t("modelPricing.json.invalid") };
  };

  return {
    form,
    update,
    json,
    setJson,
    sheet,
    show,
    errors,
    setErrors,
    validate,
    officialForm,
    isOfficial:
      (!!officialForm && isSameSheet(sheet, writeSheet(officialForm))) ||
      isSameSheet(sheet, official),
    isChanged: !isSameSheet(sheet, initial),
    openJson: () => setJson(printSheet(sheet ?? {})),
    /** Absent while the form cannot show what the text says. */
    closeJson:
      json !== null && sheet && isEditable(sheet)
        ? () => show(sheet)
        : undefined,
    restore: official ? () => show(official, isMaker) : undefined,
  };
}

/** The draft of one price. Mount it anew for another target. */
export function usePriceEditor(
  target: PricingEditorTarget,
  records: ModelPriceRecord[],
  onSaved: () => void,
) {
  const { t } = useTranslation();
  const { record } = target;
  const isCreate = target.mode === "create";
  const { data: metadata = [] } = useModelMetadata();
  const draft = usePriceDraft(record);
  const { sheet, validate, setErrors } = draft;
  const [modelId, setModelId] = useState(target.modelId);
  const [enabled, setEnabled] = useState(record?.enabled ?? true);
  /** The operator keeps the price although the official one changed or is gone. */
  const [isKept, setIsKept] = useState(false);
  const [draftLimits, setLimits] = useState<Limits | null>(null);
  const [saving, setSaving] = useState(false);

  const id = modelId.trim();
  const known = metadata.find((each) => each.model_id === id);
  const limits = draftLimits ?? limitsOf(known);
  const existing = isCreate
    ? records.find((each) => each.model_id === id)
    : undefined;
  const isPriceDirty = isKept || draft.isChanged;

  const save = async (focus: (key: string) => void) => {
    if (saving || existing) return;
    const problems: Errors = {
      ...(isCreate &&
        !id && { "model-id": t("modelPricing.errorModelIdRequired") }),
      ...validate(),
      ...limitErrors(limits, t),
    };
    setErrors(problems);
    const [first] = Object.keys(problems);
    if (first) return focus(first);
    const input: SaveModelPriceInput = { enabled };
    if (isPriceDirty || isCreate)
      input.custom = draft.isOfficial ? null : sheet;
    setSaving(true);
    try {
      await saveModelPriceOptimistic(id, input, records, (error) =>
        toastApiError(error, t, t("modelPricing.saveFailed")),
      );
      if (draftLimits) await saveLimits(id, draftLimits, metadata, t);
      toast.success(t("modelPricing.saveSuccess"));
      onSaved();
    } catch {
      return;
    } finally {
      setSaving(false);
    }
  };

  const fill = (next: PriceSheet, provider: Partial<Limits>) => {
    draft.show(next);
    if (Object.values(provider).some(Boolean))
      setLimits({ ...limits, ...provider });
  };

  return {
    ...draft,
    modelId,
    setModelId,
    enabled,
    setEnabled,
    isKept,
    setIsKept,
    limits,
    setLimits,
    known,
    existing,
    fill,
    save,
    saving,
    isPriceDirty,
    dirty:
      isPriceDirty ||
      draftLimits !== null ||
      enabled !== (record?.enabled ?? true) ||
      id !== target.modelId,
    /** What the estimate charges by. */
    validSheet: Object.keys(validate()).length ? null : sheet,
  };
}

export type PriceEditor = ReturnType<typeof usePriceEditor>;
