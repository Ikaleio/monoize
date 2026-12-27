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
import type { User } from "@/lib/api";
import { useUserApiKeys } from "@/lib/swr";

/** UP16: disabling another user states how many keys stop working; self-disable is playful and inert. */
export function DisableUserDialog({
  user,
  isSelf,
  onCancel,
  onConfirm,
}: {
  user: User | null;
  isSelf: boolean;
  onCancel: () => void;
  onConfirm: (user: User) => void;
}) {
  const { t } = useTranslation();
  const { data: keys } = useUserApiKeys(user && !isSelf ? user.id : null);

  return (
    <AlertDialog
      open={user !== null}
      onOpenChange={(open) => {
        if (!open) onCancel();
      }}
    >
      <AlertDialogContent>
        {isSelf ? (
          <>
            <AlertDialogHeader>
              <AlertDialogTitle>{t("users.selfDisableTitle")}</AlertDialogTitle>
              <AlertDialogDescription>
                {t("users.selfDisableDescription")}
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>
                {t("users.selfDisableCancel")}
              </AlertDialogCancel>
              <AlertDialogAction onClick={onCancel}>
                {t("users.selfDisableStillCancel")}
              </AlertDialogAction>
            </AlertDialogFooter>
          </>
        ) : (
          <>
            <AlertDialogHeader>
              <AlertDialogTitle>
                {t("users.disableTitle", { name: user?.username })}
              </AlertDialogTitle>
              <AlertDialogDescription>
                {keys
                  ? t("users.disableDescription", {
                      name: user?.username,
                      count: keys.length,
                    })
                  : t("users.disableDescriptionNoCount", {
                      name: user?.username,
                    })}
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
              <AlertDialogAction
                className={buttonVariants({ variant: "destructive" })}
                onClick={() => {
                  if (user) onConfirm(user);
                }}
              >
                {t("users.disableConfirm")}
              </AlertDialogAction>
            </AlertDialogFooter>
          </>
        )}
      </AlertDialogContent>
    </AlertDialog>
  );
}
