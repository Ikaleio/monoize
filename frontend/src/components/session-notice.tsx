import { useTranslation } from "react-i18next";
import { StatusAlert } from "@/components/ui/status";
import type { SessionConfirmationError } from "@/lib/login-session";

interface SessionNoticeProps {
  outcome: string;
  failure: SessionConfirmationError;
  lan?: boolean;
  className?: string;
}

/** Distinguish completed account changes from a failed session check. */
export function SessionNotice({
  outcome,
  failure,
  lan,
  className,
}: SessionNoticeProps) {
  const { t } = useTranslation();
  const rejected = failure.messageKey === "auth.errors.sessionRejected";
  const disabled = failure.messageKey === "auth.errors.accountDisabled";
  const detail =
    lan && rejected ? "auth.errors.sessionRejectedLan" : failure.messageKey;
  const passwordChanged = outcome === "auth.passwordChanged";
  const title =
    passwordChanged && !disabled
      ? "auth.signInAgain"
      : "auth.sessionNotConfirmed";

  return (
    <StatusAlert
      className={className}
      variant="warning"
      title={t(title)}
      description={
        <>
          {t(passwordChanged && disabled ? "auth.passwordSaved" : outcome)}{" "}
          {t(detail)}
        </>
      }
    />
  );
}
