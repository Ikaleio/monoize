import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Pencil } from "lucide-react";
import { toast } from "sonner";
import { GroupOrder } from "@/components/groups/group-order";
import { GroupMultiSelect } from "@/components/groups/GroupPicker";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogCancel,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { FieldError } from "@/components/ui/field";
import { SectionCard } from "@/components/ui/form-cards";
import type { Group } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { automaticGroups } from "@/lib/group-access";
import { setAutoGroupsOptimistic } from "@/lib/swr-groups";

function AutoGroupsForm({
  groups,
  value,
  onChange,
  onClose,
}: {
  groups: Group[];
  value: string[];
  onChange: (groupIds: string[]) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [saving, setSaving] = useState(false);
  const empty = value.length === 0;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (empty || saving) return;
    setSaving(true);
    try {
      await setAutoGroupsOptimistic(value, groups);
      toast.success(t("groups.autoGroupsSaved"));
      onClose();
    } catch (error) {
      toastApiError(error, t, t("groups.updateFailed"));
    } finally {
      setSaving(false);
    }
  };

  return (
    <form className="flex min-h-0 flex-col" onSubmit={submit}>
      <DialogHeader className="shrink-0 border-b px-6 py-4">
        <DialogTitle>{t("groups.autoGroups")}</DialogTitle>
        <DialogDescription>{t("groups.autoGroupsEditHelp")}</DialogDescription>
      </DialogHeader>
      <div className="min-h-0 flex-1 space-y-2 overflow-y-auto scrollbar-gutter-stable px-6 py-4">
        <GroupMultiSelect
          value={value}
          groups={groups}
          loading={false}
          sortable
          disabled={saving}
          onChange={onChange}
        />
        {empty ? (
          <FieldError>{t("groups.autoGroupsRequired")}</FieldError>
        ) : null}
      </div>
      <DialogFooter className="shrink-0 border-t px-6 py-4">
        <DialogCancel disabled={saving} />
        <Button type="submit" disabled={saving || empty}>
          {saving ? t("common.saving") : t("common.save")}
        </Button>
      </DialogFooter>
    </form>
  );
}

/** The list of groups that Auto and Lowest cost may use. */
export function AutoGroups({ groups }: { groups: Group[] }) {
  const { t } = useTranslation();
  const automatic = automaticGroups(groups);
  const savedIds = automatic.map((group) => group.id);
  const [draft, setDraft] = useState<string[] | null>(null);

  return (
    <>
      <SectionCard
        title={t("groups.autoGroups")}
        description={t("groups.autoGroupsHelp")}
        control={
          <Button
            variant="outline"
            size="sm"
            onClick={() => setDraft(savedIds)}
          >
            <Pencil data-icon="inline-start" aria-hidden="true" />
            {t("common.edit")}
          </Button>
        }
      >
        {automatic.length > 0 ? (
          <GroupOrder groups={automatic} />
        ) : (
          <p className="text-sm text-error-foreground">
            {t("groups.autoGroupsEmpty")}
          </p>
        )}
      </SectionCard>
      <Dialog
        open={draft !== null}
        onOpenChange={(open) => !open && setDraft(null)}
      >
        <DialogContent
          dirty={draft !== null && draft.join() !== savedIds.join()}
          className="max-h-[calc(100dvh-2rem)] overflow-hidden p-0 sm:max-h-[calc(100dvh-3rem)] sm:max-w-xl"
        >
          <AutoGroupsForm
            groups={groups}
            value={draft ?? savedIds}
            onChange={setDraft}
            onClose={() => setDraft(null)}
          />
        </DialogContent>
      </Dialog>
    </>
  );
}
