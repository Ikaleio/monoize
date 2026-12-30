import { useCallback, useState } from "react";
import { usePublicSettings } from "@/lib/swr";

export function useCaptcha(setError: (key: string) => void) {
  const settings = usePublicSettings();
  const { data: publicSettings } = settings;
  const active = !!publicSettings?.captcha_enabled;
  const unavailable =
    !publicSettings || (active && !publicSettings.cap_api_endpoint);
  const [captchaToken, setCaptchaToken] = useState("");
  const [captchaHint, setCaptchaHint] = useState("");
  const [captchaResetKey, setCaptchaResetKey] = useState(0);

  const handleCaptchaError = useCallback(() => {
    setError("auth.captchaError");
  }, [setError]);

  const handleCaptchaToken = useCallback((token: string) => {
    setCaptchaToken(token);
    if (token) setCaptchaHint("");
  }, []);

  const resetCaptcha = useCallback(() => {
    setCaptchaToken("");
    setCaptchaResetKey((key) => key + 1);
  }, []);
  function ready() {
    if (unavailable) return false;
    if (!active || captchaToken) return true;
    setCaptchaHint("auth.errors.captchaRequired");
    return false;
  }
  return {
    settings,
    active,
    unavailable,
    captchaToken,
    captchaHint,
    captchaResetKey,
    handleCaptchaError,
    handleCaptchaToken,
    setCaptchaHint,
    resetCaptcha,
    ready,
  };
}
