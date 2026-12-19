import type { BadgeOverflowListItem } from "@/components/BadgeOverflowList";
import { Badge } from "@/components/ui/badge";
import type {
  ApiKey,
  RequestCaptureMode,
  RequestCaptureRetention,
} from "@/lib/api";
import type { ResponsesWsMode } from "@/lib/responses-policy";

/** Advanced key settings that change how Monoize handles each request. */
export interface KeyBehaviorForm {
  reasoningEnvelopeEnabled: boolean;
  requestCaptureMode: RequestCaptureMode;
  requestCaptureRetention: RequestCaptureRetention;
  responsesWsMode: ResponsesWsMode;
}

export const DEFAULT_KEY_BEHAVIOR: KeyBehaviorForm = {
  reasoningEnvelopeEnabled: true,
  requestCaptureMode: "off",
  requestCaptureRetention: "24h",
  responsesWsMode: "auto",
};

export function keyBehaviorFromKey(key: ApiKey): KeyBehaviorForm {
  return {
    reasoningEnvelopeEnabled: key.reasoning_envelope_enabled ?? true,
    requestCaptureMode: key.request_capture_mode ?? "off",
    requestCaptureRetention: key.request_capture_retention ?? "24h",
    responsesWsMode: key.responses_ws_mode ?? "auto",
  };
}

/** Create and update fields for the behavior settings. */
export function keyBehaviorInput(form: KeyBehaviorForm) {
  return {
    reasoning_envelope_enabled: form.reasoningEnvelopeEnabled,
    request_capture_mode: form.requestCaptureMode,
    request_capture_retention: form.requestCaptureRetention,
    responses_ws_mode: form.responsesWsMode,
  };
}

function behaviorBadge(
  key: string,
  variant: "secondary" | "outline",
  label: string,
  help: string,
): BadgeOverflowListItem {
  return {
    key,
    collapsed: (
      <Badge variant={variant} className="px-1.5 text-xs">
        {label}
      </Badge>
    ),
    full: (
      <Badge variant={variant} className="max-w-none px-1.5 text-xs">
        <span className="whitespace-nowrap">
          {label}: {help}
        </span>
      </Badge>
    ),
  };
}

/** Key list badges for request capture and forced named Responses streams. */
export function keyBehaviorBadges(
  apiKey: ApiKey,
  t: (key: string) => string,
): BadgeOverflowListItem[] {
  const items: BadgeOverflowListItem[] = [];
  if (apiKey.request_capture_mode !== "off") {
    const abnormal = apiKey.request_capture_mode === "capture-only-abnormal";
    items.push(
      behaviorBadge(
        "request-capture",
        abnormal ? "secondary" : "outline",
        t(
          abnormal ? "apiKeys.captureBadgeAbnormal" : "apiKeys.captureBadgeAll",
        ),
        t(
          abnormal
            ? "apiKeys.requestCaptureModeAbnormalHelp"
            : "apiKeys.requestCaptureModeAllHelp",
        ),
      ),
    );
  }
  if (apiKey.responses_ws_mode === "force_named") {
    items.push(
      behaviorBadge(
        "responses-ws-mode",
        "outline",
        t("apiKeys.responsesWsBadge"),
        t("apiKeys.responsesWsModeForceNamedHelp"),
      ),
    );
  }
  return items;
}
