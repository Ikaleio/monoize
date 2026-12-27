import {
  useEffect,
  useEffectEvent,
  useId,
  useMemo,
  useState,
  type FormEvent,
} from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight, RotateCcw } from "lucide-react";
import { Badge } from "@/components/ui/badge";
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
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import {
  isSameSheet,
  officialNews,
  type ModelPriceRecord,
  type PriceSheet,
} from "@/lib/price-sheet";
import { PriceFields } from "./PriceFields";
import { SIDES, isEditable, readSheet, writeSheet } from "./price-form";
import {
  SOURCE_NAMES,
  currentRate,
  formatRate,
  type PricingEditorTarget,
} from "./shared";
import { LIMITS, usePriceEditor, type PriceEditor } from "./use-price-editor";

interface SectionProps {
  idPrefix: string;
  editor: PriceEditor;
}

function ModelIdField({
  idPrefix,
  editor,
  isFixed,
  onEdit,
}: SectionProps & {
  isFixed: boolean;
  onEdit: (record: ModelPriceRecord) => void;
}) {
  const { t } = useTranslation();
  const { modelId, setModelId, existing, errors } = editor;
  const id = `${idPrefix}-model-id`;
  const error = errors["model-id"];
  return (
    <div className="space-y-2">
      <Label htmlFor={id}>{t("modelPricing.modelId")}</Label>
      <Input
        id={id}
        value={modelId}
        onChange={(event) => setModelId(event.target.value)}
        placeholder="gpt-6.3-astra"
        className="font-mono"
        autoComplete="off"
        disabled={isFixed}
        aria-required
        aria-invalid={error || existing ? true : undefined}
        aria-describedby={error || existing ? `${id}-error` : undefined}
      />
      {existing ? (
        <div
          id={`${id}-error`}
          role="alert"
          className="flex flex-wrap items-center gap-2 text-sm text-error-foreground"
        >
          {t("modelPricing.errorModelExists")}
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => onEdit(existing)}
          >
            {t("modelPricing.editInstead")}
          </Button>
        </div>
      ) : (
        error && <FieldError id={`${id}-error`}>{error}</FieldError>
      )}
    </div>
  );
}

/** Whose price this is, and the way back to the official one. */
function PriceStatus({
  idPrefix,
  editor,
  record,
}: SectionProps & { record: ModelPriceRecord | null }) {
  const { t } = useTranslation();
  const { enabled, setEnabled, isOfficial, restore, isKept, setIsKept } =
    editor;
  const source =
    record?.source && (SOURCE_NAMES[record.source] ?? record.source);
  const isRetired = !!record?.retired && !record.custom && !editor.isPriceDirty;
  const news = record && !isKept && !isOfficial ? officialNews(record) : null;
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 rounded-lg border p-3">
        <div className="flex items-center gap-2">
          <Switch
            id={`${idPrefix}-enabled`}
            checked={enabled}
            onCheckedChange={setEnabled}
          />
          <Label htmlFor={`${idPrefix}-enabled`}>
            {t("modelPricing.enabled")}
          </Label>
        </div>
        <Badge variant={isOfficial || isRetired ? "secondary" : "default"}>
          {isRetired
            ? t("modelPricing.retired")
            : isOfficial
              ? t("modelPricing.officialFrom", { source })
              : t("modelPricing.custom")}
        </Badge>
        {restore && !isOfficial && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="ml-auto h-7"
            onClick={() => {
              setIsKept(false);
              restore();
            }}
          >
            <RotateCcw aria-hidden="true" />
            {t("modelPricing.restoreOfficial")}
          </Button>
        )}
        {!isRetired && (
          <p className="basis-full text-xs text-muted-foreground">
            {t(
              isOfficial
                ? "modelPricing.officialHint"
                : "modelPricing.customHint",
            )}
          </p>
        )}
      </div>
      {(isRetired || news) && (
        <div
          role="status"
          className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-warning-border bg-warning-soft p-3 text-sm text-warning-foreground"
        >
          <span className="min-w-0 flex-1 basis-60">
            {t(
              isRetired
                ? "modelPricing.retiredNotice"
                : `modelPricing.official_${news}_notice`,
            )}
          </span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="text-foreground"
            onClick={() => setIsKept(true)}
          >
            {t(
              isRetired ? "modelPricing.keepRetired" : "modelPricing.keepMine",
            )}
          </Button>
        </div>
      )}
    </div>
  );
}

interface Variant {
  provider: string;
  cost: PriceSheet;
  limits: { maxTokens?: string; maxOutputTokens?: string };
}

/** The offers of other providers for this model, which models.dev lists next to that of its maker. */
function variantsOf(raw: Record<string, unknown> | undefined): Variant[] {
  type Offer = {
    cost?: PriceSheet;
    limit?: { context?: number; output?: number };
  };
  const offers = Object.entries(
    (raw?.providers ?? {}) as Record<string, Offer>,
  );
  return offers
    .flatMap(([provider, { cost, limit }]) => {
      const isPriced = cost?.text?.input?.price || cost?.image?.output?.unit;
      if (!cost || !isPriced || !isEditable(cost)) return [];
      const limits: Variant["limits"] = {};
      if (limit?.context) limits.maxTokens = String(limit.context);
      if (limit?.output) limits.maxOutputTokens = String(limit.output);
      return [{ provider, cost, limits }];
    })
    .sort((a, b) => a.provider.localeCompare(b.provider));
}

/** Prices of other providers to start from. A new price starts from one of them on its own. */
function VariantField({
  idPrefix,
  editor,
  isCreate,
}: SectionProps & { isCreate: boolean }) {
  const { t } = useTranslation();
  const [applied, setApplied] = useState("");
  const raw = editor.known?.raw_json;
  const variants = useMemo(() => variantsOf(raw), [raw]);
  const apply = ({ provider, cost, limits }: Variant) => {
    editor.fill(cost, limits);
    setApplied(provider);
  };
  const isBlank = isCreate && !applied && !editor.isPriceDirty;
  const first = isBlank
    ? (variants.find(({ provider }) => provider === "openrouter") ??
      variants[0])
    : undefined;
  const applyFirst = useEffectEvent(() => first && apply(first));
  useEffect(() => applyFirst(), [first]);
  if (variants.length === 0) return null;
  // A select ignores its current value. After any edit, the same variant has to apply again.
  const isIntact = variants.some(
    ({ provider, cost }) =>
      provider === applied &&
      isSameSheet(editor.sheet, writeSheet(readSheet(cost))),
  );
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Label
        htmlFor={`${idPrefix}-variant`}
        className="text-sm font-normal text-muted-foreground"
      >
        {t("modelPricing.variantSource")}
      </Label>
      <Select
        value={isIntact ? applied : ""}
        onValueChange={(name) =>
          apply(variants.find(({ provider }) => provider === name)!)
        }
      >
        <SelectTrigger
          id={`${idPrefix}-variant`}
          className="h-8 min-w-0 flex-1 basis-56"
        >
          <SelectValue placeholder={t("modelPricing.variantPlaceholder")} />
        </SelectTrigger>
        <SelectContent>
          {variants.map(({ provider, cost }) => (
            <SelectItem key={provider} value={provider}>
              <span className="font-medium">{provider}</span>
              <span className="ml-2 text-xs text-muted-foreground">
                {SIDES.map((side) =>
                  formatRate(currentRate({ sheet: cost }, side), t),
                ).join(" · ")}
              </span>
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

const LIMIT_LABELS = {
  maxTokens: "modelPricing.metaContext",
  maxInputTokens: "modelPricing.metaMaxInput",
  maxOutputTokens: "modelPricing.metaMaxOutput",
};

function LimitFields({ idPrefix, editor }: SectionProps) {
  const { t } = useTranslation();
  const { limits, setLimits, errors } = editor;
  return (
    <details className="group rounded-lg border">
      <summary className="flex cursor-pointer list-none items-center justify-between gap-3 p-3">
        <span className="text-sm font-medium">
          {t("modelPricing.metadataSection")}
        </span>
        <ChevronRight className="size-4 transition-transform group-open:rotate-90" />
      </summary>
      <div className="grid grid-cols-2 items-start gap-3 border-t p-3 sm:grid-cols-4">
        <div className="space-y-1">
          <Label htmlFor={`${idPrefix}-limit-mode`}>
            {t("modelPricing.metaMode")}
          </Label>
          <Input
            id={`${idPrefix}-limit-mode`}
            value={limits.mode}
            placeholder="chat"
            onChange={(event) =>
              setLimits({ ...limits, mode: event.target.value })
            }
          />
        </div>
        {LIMITS.map((name) => {
          const id = `${idPrefix}-limit-${name}`;
          const error = errors[`limit-${name}`];
          return (
            <div key={name} className="space-y-1">
              <Label htmlFor={id}>{t(LIMIT_LABELS[name])}</Label>
              <Input
                id={id}
                inputMode="numeric"
                value={limits[name]}
                aria-invalid={error ? true : undefined}
                aria-describedby={error ? `${id}-error` : undefined}
                onChange={(event) =>
                  setLimits({ ...limits, [name]: event.target.value })
                }
              />
              {error && <FieldError id={`${id}-error`}>{error}</FieldError>}
            </div>
          );
        })}
      </div>
    </details>
  );
}

const DESCRIPTIONS = {
  per_token: "modelPricing.sheetDescription",
  per_image: "modelPricing.sheetDescriptionPerImage",
  per_request: "modelPricing.sheetDescriptionPerRequest",
};

interface EditorProps {
  target: PricingEditorTarget;
  records: ModelPriceRecord[];
  onClose: () => void;
  onTargetChange: (target: PricingEditorTarget) => void;
}

function Editor({ target, records, onClose, onTargetChange }: EditorProps) {
  const { t } = useTranslation();
  const idPrefix = useId();
  const editor = usePriceEditor(target, records, onClose);
  const isCreate = target.mode === "create";
  const focus = (key: string) => {
    // The id of a rule without any price is that of its card.
    const element = document.getElementById(`${idPrefix}-${key}`);
    element?.closest("details")?.setAttribute("open", "");
    element?.focus();
    element?.scrollIntoView({ block: "center" });
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void editor.save(focus);
  };
  const section = { idPrefix, editor };
  return (
    <DialogContent
      dirty={editor.dirty}
      className="flex max-h-[calc(100dvh-2rem)] flex-col overflow-hidden p-0 sm:max-h-[calc(100dvh-3rem)] sm:max-w-3xl"
    >
      <DialogHeader className="shrink-0 border-b px-4 py-4 sm:px-6">
        <DialogTitle className="break-all pr-6 font-mono text-base">
          {isCreate ? t("modelPricing.sheetCreateTitle") : target.modelId}
        </DialogTitle>
        <DialogDescription>
          {t(DESCRIPTIONS[editor.form.mode])}
        </DialogDescription>
      </DialogHeader>
      <form
        noValidate
        className="flex min-h-0 flex-1 flex-col"
        onSubmit={submit}
      >
        {/* `relative` holds the hidden inputs of switches. They would make the dialog itself scroll. */}
        <div className="relative min-h-0 flex-1 space-y-5 overflow-y-auto scrollbar-gutter-stable px-4 pb-4 sm:px-6">
          {isCreate && (
            <ModelIdField
              {...section}
              isFixed={!!target.modelId}
              onEdit={(record) =>
                onTargetChange({
                  mode: "edit",
                  modelId: record.model_id,
                  record,
                })
              }
            />
          )}
          {!editor.existing && (
            <>
              <PriceStatus {...section} record={target.record} />
              <VariantField {...section} isCreate={isCreate} />
              <PriceFields {...section} />
              <LimitFields {...section} />
            </>
          )}
        </div>
        <DialogFooter className="shrink-0 border-t px-4 pb-4 pt-4 sm:px-6">
          <DialogCancel />
          <Button type="submit" disabled={editor.saving || !!editor.existing}>
            {t(editor.saving ? "common.saving" : "common.save")}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  );
}

/** Creates or edits the price of one model. */
export function PricingEditorDialog({
  target,
  onOpenChange,
  onTargetChange,
  records,
}: {
  target: PricingEditorTarget | null;
  onOpenChange: (open: boolean) => void;
  /** Switches the open dialog to another target ("Edit instead"). */
  onTargetChange: (target: PricingEditorTarget) => void;
  records: ModelPriceRecord[];
}) {
  // The last target stays while the dialog fades out.
  const [shown, setShown] = useState(target);
  const [opened, setOpened] = useState(0);
  if (target && target !== shown) {
    setShown(target);
    setOpened(opened + 1);
  }
  return (
    <Dialog open={!!target} onOpenChange={onOpenChange}>
      {shown && (
        <Editor
          key={opened}
          target={shown}
          records={records}
          onClose={() => onOpenChange(false)}
          onTargetChange={onTargetChange}
        />
      )}
    </Dialog>
  );
}
