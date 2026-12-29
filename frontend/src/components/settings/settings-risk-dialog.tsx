import { useTranslation } from "react-i18next";

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { buttonVariants } from "@/components/ui/button";
import type { HighRiskChange } from "./settings-diff";

interface SettingsRiskDialogProps {
  /** Risky changes to confirm; `null` closes the dialog. */
  risks: HighRiskChange[] | null;
  onCancel: () => void;
  onConfirm: () => void;
}

export function SettingsRiskDialog({
  risks,
  onCancel,
  onConfirm,
}: SettingsRiskDialogProps) {
  const { t } = useTranslation();
  return (
    <AlertDialog
      open={risks !== null}
      onOpenChange={(open) => {
        if (!open) onCancel();
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("settings.riskConfirmTitle")}</AlertDialogTitle>
          <AlertDialogDescription>
            {t("settings.riskConfirmDescription")}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <ul className="flex flex-col gap-3 text-sm">
          {(risks ?? []).map((risk) => (
            <li key={risk.entryId} className="flex flex-col gap-0.5">
              <span className="font-medium">{risk.label}</span>
              <span className="text-muted-foreground">{risk.risk}</span>
            </li>
          ))}
        </ul>
        <AlertDialogFooter>
          <AlertDialogCancel>{t("settings.riskConfirmBack")}</AlertDialogCancel>
          <AlertDialogAction
            className={buttonVariants({ variant: "destructive" })}
            onClick={onConfirm}
          >
            {t("settings.riskConfirmSave")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
