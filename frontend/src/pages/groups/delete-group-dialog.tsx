import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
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
import type { BillingPlan, Group } from "@/lib/api";

/** Confirms a deletion, or lists the plans that still need the group. */
export function DeleteGroupDialog({
  target,
  blockingPlans,
  deleting,
  onClose,
  onConfirm,
}: {
  target: Group | null;
  blockingPlans: BillingPlan[];
  deleting: boolean;
  onClose: () => void;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  return (
    <AlertDialog
      open={target !== null}
      onOpenChange={(open) => {
        if (!open && !deleting) onClose();
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("groups.deleteTitle")}</AlertDialogTitle>
          <AlertDialogDescription>
            {t("groups.deleteDescription", { name: target?.name })}
          </AlertDialogDescription>
        </AlertDialogHeader>
        {blockingPlans.length > 0 ? (
          <div
            role="alert"
            className="space-y-2 rounded-md border border-error-border bg-error-soft p-3 text-sm"
          >
            <p className="text-error-foreground">
              {t("groups.deleteBlockedByPlans")}
            </p>
            <ul className="list-disc pl-5">
              {blockingPlans.map((plan) => (
                <li key={plan.id}>{plan.name}</li>
              ))}
            </ul>
            <Link
              to="/dashboard/plans"
              className="text-primary underline-offset-4 hover:underline"
            >
              {t("groups.goToPlans")}
            </Link>
          </div>
        ) : null}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={deleting}>
            {t("common.cancel")}
          </AlertDialogCancel>
          <AlertDialogAction
            className={buttonVariants({ variant: "destructive" })}
            disabled={deleting || blockingPlans.length > 0}
            onClick={(event) => {
              event.preventDefault();
              onConfirm();
            }}
          >
            {t("common.delete")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
