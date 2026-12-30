import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { MonoizeLogo } from "@/components/MonoizeLogo";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { motion } from "@/components/ui/motion";
import { useShell } from "@/lib/shell";
import { useInstall } from "./use-install";

/** The whole window until a service answers for the first time. Laid out like the sign-in card. */
export function FirstRun() {
  const { t } = useTranslation();
  const { service } = useShell();
  const { installing, error, install } = useInstall();
  if (service !== "missing" && !installing) {
    return (
      <div
        role="status"
        className="flex h-dvh items-center justify-center bg-background text-sm text-muted-foreground"
      >
        {/* A running service answers at once, and a message that only flashes helps nobody. */}
        <motion.span
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          transition={{ delay: 0.4 }}
        >
          {t("service.connecting")}
        </motion.span>
      </div>
    );
  }
  return (
    <main className="flex h-dvh items-center justify-center bg-background p-4">
      <Card className="w-full max-w-md">
        <CardHeader className="text-center">
          <MonoizeLogo className="mx-auto mb-2 size-12 text-foreground" />
          <CardTitle className="text-2xl">
            <h1 className="font-display">Monoize</h1>
          </CardTitle>
          <CardDescription className="text-balance">
            {t("service.installHint")}
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          {error && (
            <Alert variant="destructive">
              <AlertDescription className="[overflow-wrap:anywhere]">
                {error}
              </AlertDescription>
            </Alert>
          )}
          <Button
            className="w-full"
            disabled={installing}
            onClick={() => void install()}
          >
            {installing && <Loader2 className="animate-spin" aria-hidden />}
            {t(installing ? "service.installing" : "service.install")}
          </Button>
        </CardContent>
      </Card>
    </main>
  );
}
