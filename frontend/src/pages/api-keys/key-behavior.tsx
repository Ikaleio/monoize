import * as features from "@/features";
import type {
  ApiKey,
  RequestPolicies,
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
  policies: RequestPolicies;
}

export const DEFAULT_KEY_BEHAVIOR: KeyBehaviorForm = {
  reasoningEnvelopeEnabled: true,
  requestCaptureMode: "off",
  requestCaptureRetention: "24h",
  responsesWsMode: "auto",
  policies: { media_policy: {}, downstream_wire: {}, capability_overrides: [] },
};

export function keyBehaviorFromKey(key: ApiKey): KeyBehaviorForm {
  return {
    reasoningEnvelopeEnabled: key.reasoning_envelope_enabled ?? true,
    requestCaptureMode: key.request_capture_mode ?? "off",
    requestCaptureRetention: key.request_capture_retention ?? "24h",
    responsesWsMode: key.responses_ws_mode ?? "auto",
    policies: {
      media_policy: key.media_policy,
      downstream_wire: key.downstream_wire,
      capability_overrides: [],
    },
  };
}

/** Create and update fields for the behavior settings. */
export function keyBehaviorInput(form: KeyBehaviorForm) {
  return {
    reasoning_envelope_enabled: form.reasoningEnvelopeEnabled,
    ...(features.capture && {
      request_capture_mode: form.requestCaptureMode,
      request_capture_retention: form.requestCaptureRetention,
    }),
    responses_ws_mode: form.responsesWsMode,
    capability_overrides: [],
  };
}
