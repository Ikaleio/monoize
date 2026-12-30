import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";

/** The switch of the signed-in account. The server refuses to turn it off, so this only says so. */
export function SelfDisableSwitch({
  label,
  disabled,
}: {
  label: string;
  disabled: boolean;
}) {
  const { t } = useTranslation();
  const [isOpen, setIsOpen] = useState(false);
  const [insists, setInsists] = useState(false);
  return (
    <>
      <Switch
        className="align-middle"
        checked
        aria-label={label}
        disabled={disabled}
        onCheckedChange={() => {
          setInsists(false);
          setIsOpen(true);
        }}
      />
      <AlertDialog open={isOpen} onOpenChange={setIsOpen}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("users.disableSelfTitle")}</AlertDialogTitle>
            <AlertDialogDescription aria-live="polite">
              {t(
                insists
                  ? "users.disableSelfRefused"
                  : "users.disableSelfDescription",
              )}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>
              {t("users.disableSelfCancel")}
            </AlertDialogCancel>
            {!insists && (
              <Button variant="destructive" onClick={() => setInsists(true)}>
                {t("users.disableSelfInsist")}
              </Button>
            )}
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
