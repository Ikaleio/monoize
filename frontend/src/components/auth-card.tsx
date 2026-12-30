import type { ReactNode } from "react";
import { motion } from "framer-motion";
import { useTranslation } from "react-i18next";
import { MonoizeLogo } from "@/components/MonoizeLogo";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Skeleton } from "@/components/ui/skeleton";
import { CapCaptcha } from "@/components/CapCaptcha";
import { LanguageDropdown, ThemeDropdown } from "@/components/preference-menus";
import type { useCaptcha } from "@/hooks/use-captcha";
import { usePublicSettings } from "@/lib/swr";

const containerVariants = {
  hidden: { opacity: 0 },
  visible: {
    opacity: 1,
    transition: {
      staggerChildren: 0.1,
      delayChildren: 0.2,
    },
  },
};

const itemVariants = {
  hidden: { opacity: 0, y: 20 },
  visible: { opacity: 1, y: 0 },
};

export function AuthCard({
  children,
  description,
}: {
  children: ReactNode;
  description?: string;
}) {
  const { data: publicSettings, error: publicSettingsError } =
    usePublicSettings();
  const siteDescription =
    description ?? publicSettings?.site_description?.trim();
  return (
    <div className="h-dvh overflow-y-auto overscroll-contain scrollbar-gutter-stable p-4">
      <div className="flex min-h-full flex-col gap-4">
        <motion.div
          initial={{ opacity: 0, y: -20 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.3, ease: [0.16, 1, 0.3, 1] }}
          className="flex shrink-0 justify-end gap-2"
        >
          <ThemeDropdown iconOnly />
          <LanguageDropdown iconOnly />
        </motion.div>

        <motion.div
          initial="hidden"
          animate="visible"
          variants={containerVariants}
          className="my-auto w-full max-w-md shrink-0 self-center"
        >
          <Card className="overflow-hidden">
            <CardHeader className="text-center max-sm:p-4">
              <motion.div
                variants={itemVariants}
                className="mx-auto mb-4 size-14 text-foreground max-sm:mb-1 max-sm:size-10"
              >
                <MonoizeLogo className="h-full w-full" />
              </motion.div>
              <motion.div variants={itemVariants}>
                {publicSettings ? (
                  <CardTitle className="text-2xl">
                    <h1 className="font-display">{publicSettings.site_name}</h1>
                  </CardTitle>
                ) : publicSettingsError ? (
                  <CardTitle className="text-2xl">
                    <h1 className="font-display">Monoize</h1>
                  </CardTitle>
                ) : (
                  <Skeleton className="mx-auto h-8 w-48" />
                )}
              </motion.div>
              {publicSettings ? (
                siteDescription ? (
                  <motion.div variants={itemVariants}>
                    <CardDescription>{siteDescription}</CardDescription>
                  </motion.div>
                ) : null
              ) : publicSettingsError ? null : (
                <Skeleton className="mx-auto h-4 w-40" />
              )}
            </CardHeader>
            <CardContent className="max-sm:px-4 max-sm:pb-4">
              {children}
            </CardContent>
          </Card>
        </motion.div>
      </div>
    </div>
  );
}

export function CaptchaField({
  state,
}: {
  state: ReturnType<typeof useCaptcha>;
}) {
  const { t, i18n } = useTranslation();
  const {
    settings: {
      data: publicSettings,
      error: publicSettingsError,
      isLoading: publicSettingsLoading,
      isValidating: publicSettingsValidating,
      mutate: retryPublicSettings,
    },
    captchaHint,
    captchaToken,
    captchaResetKey,
    handleCaptchaToken,
    handleCaptchaError,
  } = state;
  if (publicSettings && !publicSettings.captcha_enabled) return null;
  return (
    <div className="space-y-2">
      {publicSettingsError && !publicSettings ? (
        <Alert variant="destructive">
          <AlertDescription className="flex flex-wrap items-center justify-between gap-3">
            <span className="min-w-0 flex-1 basis-40">
              {t("auth.settingsLoadFailed")}
            </span>
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={publicSettingsValidating}
              onClick={() => void retryPublicSettings()}
            >
              {t(publicSettingsValidating ? "common.loading" : "common.retry")}
            </Button>
          </AlertDescription>
        </Alert>
      ) : publicSettingsLoading ? (
        <Skeleton className="h-12 w-full rounded-md" />
      ) : publicSettings?.captcha_enabled &&
        !publicSettings.cap_api_endpoint ? (
        <Alert variant="destructive">
          <AlertDescription>{t("auth.captchaUnavailable")}</AlertDescription>
        </Alert>
      ) : publicSettings?.captcha_enabled && publicSettings.cap_api_endpoint ? (
        <>
          <CapCaptcha
            key={i18n.language}
            apiEndpoint={publicSettings.cap_api_endpoint}
            language={i18n.language}
            resetKey={captchaResetKey}
            onTokenChange={handleCaptchaToken}
            onError={handleCaptchaError}
          />
          {captchaHint && !captchaToken ? (
            <p role="alert" className="text-sm text-error-foreground">
              {t(captchaHint)}
            </p>
          ) : null}
        </>
      ) : null}
    </div>
  );
}
