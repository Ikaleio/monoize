import { useTranslation } from "react-i18next";
import { SectionCard, SwitchField } from "@/components/ui/form-cards";
import { SegmentedControl } from "@/components/ui/segmented-control";
import type { RequestCaptureMode, RequestCaptureRetention } from "@/lib/api";
import type { ResponsesWsMode } from "@/lib/responses-policy";
import type { KeyBehaviorForm } from "./key-behavior";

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

/** Reasoning envelope and request capture behavior controls. */
export function KeyBehaviorFields({
  form,
  onFormChange,
}: {
  form: KeyBehaviorForm;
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
    </>
  );
}
