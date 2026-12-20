import { useTranslation } from "react-i18next";
import { ArrowRightLeft, Settings2 } from "lucide-react";
import { CapabilityOverridesEditor } from "@/components/capabilities/scoped-policies";
import { MediaPolicyEditor } from "@/components/media/media-policy-editor";
import { ModelRedirectsEditor } from "@/components/settings/model-redirects-editor";
import { TransformChainEditor } from "@/components/transforms/transform-chain-editor";
import { DownstreamWireEditor } from "@/components/wire/downstream-wire-editor";
import type { ValidityTracker } from "@/components/capabilities/capability-controls";
import { FieldError } from "@/components/ui/field";
import { SectionCard, SwitchField } from "@/components/ui/form-cards";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { SegmentedControl } from "@/components/ui/segmented-control";
import type {
  RequestCaptureMode,
  RequestCaptureRetention,
  TransformRegistryItem,
} from "@/lib/api";
import type { ResponsesWsMode } from "@/lib/responses-policy";
import type { KeyBehaviorForm } from "./key-behavior";
import type { KeyForm, KeyFormErrors } from "./key-form-state";

const CAPTURE_MODES: readonly RequestCaptureMode[] = [
  "off",
  "capture-only-abnormal",
  "capture-all",
];

const CAPTURE_RETENTIONS: readonly RequestCaptureRetention[] = [
  "5m",
  "1h",
  "24h",
  "7d",
];

const WS_MODES: readonly ResponsesWsMode[] = ["auto", "force_named"];

/** Responses over WebSocket routing mode control. */
export function KeyResponsesWsField({
  value,
  onChange,
}: {
  value: ResponsesWsMode;
  onChange: (value: ResponsesWsMode) => void;
}) {
  const { t } = useTranslation();
  return (
    <SectionCard
      title={t("apiKeys.responsesWsMode")}
      description={t(
        value === "force_named"
          ? "apiKeys.responsesWsModeForceNamedHelp"
          : "apiKeys.responsesWsModeAutoHelp",
      )}
      control={
        <SegmentedControl
          value={value}
          options={WS_MODES}
          onChange={onChange}
          ariaLabel={t("apiKeys.responsesWsMode")}
          label={(option) =>
            t(
              option === "force_named"
                ? "apiKeys.responsesWsModeForceNamed"
                : "apiKeys.responsesWsModeAuto",
            )
          }
        />
      }
    />
  );
}

/** Per-key behavior, including the model-scoped request and response policies. */
export function KeyBehaviorFields({
  form,
  canManageSystem,
  validity,
  onFormChange,
}: {
  form: KeyBehaviorForm;
  canManageSystem: boolean;
  validity: ValidityTracker;
  onFormChange: (patch: Partial<KeyBehaviorForm>) => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      <SwitchField
        id="key-reasoning-envelope"
        label={t("apiKeys.reasoningEnvelopeEnabled")}
        description={t("apiKeys.reasoningEnvelopeHelp")}
        checked={form.reasoningEnvelopeEnabled}
        onCheckedChange={(reasoningEnvelopeEnabled) =>
          onFormChange({ reasoningEnvelopeEnabled })
        }
      />
      <SectionCard
        title={t("apiKeys.requestCaptureMode")}
        description={t("apiKeys.requestCaptureHelp")}
        control={
          <SegmentedControl
            value={form.requestCaptureMode}
            options={CAPTURE_MODES}
            onChange={(requestCaptureMode) =>
              onFormChange({ requestCaptureMode })
            }
            ariaLabel={t("apiKeys.requestCaptureMode")}
            label={(option) =>
              t(
                option === "off"
                  ? "apiKeys.requestCaptureModeOff"
                  : option === "capture-all"
                    ? "apiKeys.requestCaptureModeAll"
                    : "apiKeys.requestCaptureModeAbnormal",
              )
            }
          />
        }
      >
        {form.requestCaptureMode !== "off" ? (
          <div className="flex flex-wrap items-center justify-between gap-3 border-t pt-3">
            <div className="min-w-0 flex-1 space-y-0.5">
              <div className="text-sm font-medium">
                {t("apiKeys.requestCaptureRetention")}
              </div>
              <p className="text-xs text-muted-foreground">
                {t("apiKeys.requestCaptureRetentionHelp")}
              </p>
            </div>
            <SegmentedControl
              value={form.requestCaptureRetention}
              options={CAPTURE_RETENTIONS}
              onChange={(requestCaptureRetention) =>
                onFormChange({ requestCaptureRetention })
              }
              ariaLabel={t("apiKeys.requestCaptureRetention")}
              label={(option) => option}
            />
          </div>
        ) : null}
      </SectionCard>
      <MediaPolicyEditor
        value={form.policies.media_policy}
        validity={validity}
        onChange={(media_policy) =>
          onFormChange({ policies: { ...form.policies, media_policy } })
        }
      />
      <DownstreamWireEditor
        value={form.policies.downstream_wire}
        validity={validity}
        onChange={(downstream_wire) =>
          onFormChange({ policies: { ...form.policies, downstream_wire } })
        }
      />
      <CapabilityOverridesEditor
        value={form.policies.capability_overrides}
        validity={validity}
        restricted={!canManageSystem}
        onChange={(capability_overrides) =>
          onFormChange({ policies: { ...form.policies, capability_overrides } })
        }
      />
    </>
  );
}

interface RoutingBehaviorTabProps {
  validity: ValidityTracker;
  form: KeyForm;
  errors: KeyFormErrors;
  canManageSystem: boolean;
  transformRegistry: TransformRegistryItem[];
  transformRegistryLoading: boolean;
  onFormChange: (patch: Partial<KeyForm>) => void;
}

export function RoutingBehaviorTab({
  validity,
  form,
  errors,
  canManageSystem,
  transformRegistry,
  transformRegistryLoading,
  onFormChange,
}: RoutingBehaviorTabProps) {
  const { t } = useTranslation();
  return (
    <div className="space-y-6">
      <div className="space-y-3">
        <h3 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
          {t("apiKeys.policyCategory.routing")}
        </h3>
        <SectionCard
          title={
            <Label htmlFor="key-max-multiplier" className="cursor-pointer">
              {t("apiKeys.maxMultiplier")}
            </Label>
          }
          description={t("apiKeys.maxMultiplierHelp")}
          control={
            <div className="relative w-36">
              <Input
                id="key-max-multiplier"
                type="text"
                inputMode="decimal"
                className="pr-7 font-mono tabular-nums"
                value={form.maxMultiplier}
                aria-invalid={errors.maxMultiplier ? true : undefined}
                onChange={(event) =>
                  onFormChange({ maxMultiplier: event.target.value })
                }
                placeholder={t("apiKeys.maxMultiplierPlaceholder")}
              />
              <span
                aria-hidden="true"
                className="pointer-events-none absolute right-2.5 top-1/2 -translate-y-1/2 text-sm text-muted-foreground"
              >
                ×
              </span>
            </div>
          }
        >
          {errors.maxMultiplier ? (
            <FieldError>{errors.maxMultiplier}</FieldError>
          ) : null}
        </SectionCard>

        <KeyResponsesWsField
          value={form.responsesWsMode}
          onChange={(responsesWsMode) => onFormChange({ responsesWsMode })}
        />

        <SectionCard
          title={
            <span className="inline-flex items-center gap-2">
              <ArrowRightLeft
                className="size-4 text-muted-foreground"
                aria-hidden="true"
              />
              {t("apiKeys.modelRedirects")}
            </span>
          }
        >
          <ModelRedirectsEditor
            value={form.modelRedirects}
            emptyText={t("apiKeys.modelRedirectsEmpty")}
            onChange={(modelRedirects) => onFormChange({ modelRedirects })}
          />
        </SectionCard>
      </div>

      <div className="space-y-3 border-t pt-5">
        <h3 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
          {t("apiKeys.policyCategory.behavior")}
        </h3>
        <KeyBehaviorFields
          form={form}
          onFormChange={onFormChange}
          validity={validity}
          canManageSystem={canManageSystem}
        />
        {canManageSystem ? (
          <SectionCard
            title={
              <span className="inline-flex items-center gap-2">
                <Settings2
                  className="size-4 text-muted-foreground"
                  aria-hidden="true"
                />
                {t("transforms.titleApiKey")}
              </span>
            }
          >
            <div id="key-transforms" tabIndex={-1} className="space-y-2">
              <TransformChainEditor
                layer="apiKey"
                value={form.transforms}
                registry={transformRegistry}
                loading={transformRegistryLoading}
                onChange={(transforms) => onFormChange({ transforms })}
              />
              {errors.transforms ? (
                <FieldError>{errors.transforms}</FieldError>
              ) : null}
            </div>
          </SectionCard>
        ) : null}
      </div>
    </div>
  );
}
