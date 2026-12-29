import { useEffect, useRef, useState, type ReactNode } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { useServiceEvents } from "@/lib/service";
import { ShellError, startShell, useShell } from "@/lib/shell";
import { revalidateAll } from "@/lib/swr";
import { FirstRun } from "./first-run";
import { toastShellError } from "./shell-error";

/**
 * Connects the page to its window. Until a service answers for the first time there is nothing to
 * show, so the first-run screen takes the place of the pages. After that they stay, whatever happens.
 */
export function ShellGate({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { service } = useShell();
  const online = service === "online";
  const [reached, setReached] = useState(online);
  if (online && !reached) setReached(true);
  const wasOnline = useRef(false);
  // Read by a listener that must not be set up again when the language or the page changes.
  const latest = useRef<{ t: TFunction; navigate: typeof navigate }>({
    t,
    navigate,
  });

  useEffect(() => {
    latest.current = { t, navigate };
  }, [t, navigate]);

  useEffect(
    () =>
      startShell({
        onSettings: () =>
          void latest.current.navigate("/dashboard/admin-settings"),
        onFailure: (error: ShellError) =>
          toastShellError(error, latest.current.t),
      }),
    [],
  );

  useServiceEvents(online);
  useEffect(() => {
    if (!online) return;
    // The first answers are on their way already. After an outage everything may have changed.
    if (wasOnline.current) void revalidateAll();
    wasOnline.current = true;
  }, [online]);

  return reached ? children : <FirstRun />;
}
