import { useTranslation } from "react-i18next";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import type { RequestCaptureMode, RequestCaptureRetention } from "@/lib/api";
import type { ResponsesWsMode } from "@/lib/responses-policy";
import type { KeyBehaviorForm } from "./key-behavior";

function RequestCaptureFields({
  form,
  onFormChange,
}: {
  form: KeyBehaviorForm;
  onFormChange: (patch: Partial<KeyBehaviorForm>) => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      <div className="space-y-1">
        <Label htmlFor="key-capture-mode">
          {t("apiKeys.requestCaptureMode")}
        </Label>
        <Select
          value={form.requestCaptureMode}
          onValueChange={(value) =>
            onFormChange({ requestCaptureMode: value as RequestCaptureMode })
          }
        >
          <SelectTrigger id="key-capture-mode">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="off">
              {t("apiKeys.requestCaptureModeOff")}
            </SelectItem>
            <SelectItem value="capture-all">
              {t("apiKeys.requestCaptureModeAll")}
            </SelectItem>
            <SelectItem value="capture-only-abnormal">
              {t("apiKeys.requestCaptureModeAbnormal")}
            </SelectItem>
          </SelectContent>
        </Select>
        <p className="text-sm text-muted-foreground">
          {t("apiKeys.requestCaptureHelp")}
        </p>
      </div>
      {form.requestCaptureMode !== "off" && (
        <div className="space-y-1">
          <Label htmlFor="key-capture-retention">
            {t("apiKeys.requestCaptureRetention")}
          </Label>
          <Select
            value={form.requestCaptureRetention}
            onValueChange={(value) =>
              onFormChange({
                requestCaptureRetention: value as RequestCaptureRetention,
              })
            }
          >
            <SelectTrigger id="key-capture-retention">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="5m">
                {t("apiKeys.requestCaptureRetention5m")}
              </SelectItem>
              <SelectItem value="1h">
                {t("apiKeys.requestCaptureRetention1h")}
              </SelectItem>
              <SelectItem value="24h">
                {t("apiKeys.requestCaptureRetention24h")}
              </SelectItem>
              <SelectItem value="7d">
                {t("apiKeys.requestCaptureRetention7d")}
              </SelectItem>
            </SelectContent>
          </Select>
          <p className="text-sm text-muted-foreground">
            {t("apiKeys.requestCaptureRetentionHelp")}
          </p>
        </div>
      )}
    </>
  );
}

/** Reasoning envelope, request capture, and Responses WebSocket controls. */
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
      <div className="space-y-1">
        <div className="flex items-center gap-2">
          <Switch
            id="key-reasoning-envelope"
            checked={form.reasoningEnvelopeEnabled}
            onCheckedChange={(reasoningEnvelopeEnabled) =>
              onFormChange({ reasoningEnvelopeEnabled })
            }
          />
          <Label htmlFor="key-reasoning-envelope">
            {t("apiKeys.reasoningEnvelopeEnabled")}
          </Label>
        </div>
        <p className="text-sm text-muted-foreground">
          {t("apiKeys.reasoningEnvelopeHelp")}
        </p>
      </div>
      <RequestCaptureFields form={form} onFormChange={onFormChange} />
      <div className="space-y-1">
        <Label htmlFor="key-responses-ws-mode">
          {t("apiKeys.responsesWsMode")}
        </Label>
        <Select
          value={form.responsesWsMode}
          onValueChange={(value) =>
            onFormChange({ responsesWsMode: value as ResponsesWsMode })
          }
        >
          <SelectTrigger id="key-responses-ws-mode">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="auto">
              {t("apiKeys.responsesWsModeAuto")}
            </SelectItem>
            <SelectItem value="force_named">
              {t("apiKeys.responsesWsModeForceNamed")}
            </SelectItem>
          </SelectContent>
        </Select>
        <p className="text-sm text-muted-foreground">
          {t(
            form.responsesWsMode === "force_named"
              ? "apiKeys.responsesWsModeForceNamedHelp"
              : "apiKeys.responsesWsModeAutoHelp",
          )}
        </p>
      </div>
    </>
  );
}
