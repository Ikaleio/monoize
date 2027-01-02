import type { ReactNode, Ref } from "react";
import { useTranslation } from "react-i18next";

import { Card } from "@/components/ui/card";
import { FieldError } from "@/components/ui/field";
import { Label } from "@/components/ui/label";
import { cn } from "@/lib/utils";
import {
  SETTINGS_GROUPS,
  getSettingEntry,
  type SettingEntryId,
  type SettingsCategory,
  type SettingsGroup as SettingsGroupModel,
  type SettingsGroupId,
} from "./settings-categories";
import { useSettingsRowState } from "./settings-context";
import { useEntryVisible, useGroupVisible } from "./settings-search";

interface SettingsBodyProps {
  header: ReactNode;
  /** Search input and category navigation. */
  aside: ReactNode;
  contentRef?: Ref<HTMLDivElement>;
  children: ReactNode;
}

/**
 * Settings body geometry (SSU-5): a 13rem left column beside the content from a 56rem
 * container width; one stacked column below it. The left column starts at the top of the
 * scroll pane, title included, so it is stuck from the first pixel and never moves.
 */
export function SettingsBody({ header, aside, contentRef, children }: SettingsBodyProps) {
  return (
    <div className="min-w-0 [container-type:inline-size]">
      <div className="flex flex-col gap-3 md:gap-6 [@container(min-width:56rem)]:grid [@container(min-width:56rem)]:grid-cols-[13rem_minmax(0,1fr)] [@container(min-width:56rem)]:items-start [@container(min-width:56rem)]:gap-10">
        <div className="flex min-w-0 flex-col gap-2 md:gap-3 [@container(min-width:56rem)]:sticky [@container(min-width:56rem)]:top-0">
          {header}
          {aside}
        </div>
        {/* 3.25rem is the title and its gap, so the content starts level with the search field. */}
        <div ref={contentRef} className="flex min-w-0 flex-col gap-6 [@container(min-width:56rem)]:pt-[3.25rem]">
          {children}
        </div>
      </div>
    </div>
  );
}

interface SettingsCategorySectionProps {
  category: SettingsCategory;
  searching: boolean;
  children: ReactNode;
}

/** One category: announce the category even when navigation already shows the title (SSU-12). */
export function SettingsCategorySection({ category, children, searching }: SettingsCategorySectionProps) {
  const { t } = useTranslation();
  const headingId = `settings-category-${category.id}-title`;

  return (
    <section
      id={`settings-category-${category.id}`}
      aria-labelledby={headingId}
      className="flex min-w-0 flex-col gap-5"
    >
      <header className={cn(!searching && "max-md:sr-only [@container(min-width:56rem)]:sr-only")}>
        <h2 id={headingId} className="text-lg font-semibold tracking-tight">
          {t(category.titleKey)}
        </h2>
      </header>
      {children}
    </section>
  );
}

interface SettingsGroupProps {
  id: SettingsGroupId;
  /** Help paragraph rendered below the group body. */
  footer?: ReactNode;
  children: ReactNode;
}

/**
 * Row groups put their rows on one `Card`; editor groups render the editor bare
 * because every editor already draws its own border (SSU-13).
 */
export function SettingsGroup({ id, footer, children }: SettingsGroupProps) {
  const { t } = useTranslation();
  const visible = useGroupVisible(id);
  if (!visible) return null;

  const group: SettingsGroupModel = SETTINGS_GROUPS[id];
  return (
    <div className="flex min-w-0 flex-col gap-3">
      {group.titleKey || group.descriptionKey ? (
        <div className="flex flex-col gap-1">
          {group.titleKey ? <h3 className="text-sm font-semibold">{t(group.titleKey)}</h3> : null}
          {group.descriptionKey ? (
            <p className="text-pretty text-sm text-muted-foreground">{t(group.descriptionKey)}</p>
          ) : null}
        </div>
      ) : null}
      {group.editor ? (
        children
      ) : (
        <Card className="divide-y overflow-clip [container-type:inline-size]">{children}</Card>
      )}
      {footer ? <p className="text-pretty text-sm text-muted-foreground">{footer}</p> : null}
    </div>
  );
}

interface SettingRowFrameProps {
  /** Row DOM id suffix. The control must use the same id so that the label binds to it. */
  id: string;
  label: ReactNode;
  labelTitle?: string;
  /** Shown after the label, for example a `ModifiedDot`. */
  marker?: ReactNode;
  description?: ReactNode;
  error?: string | null;
  /** Switch rows keep the switch beside the label at every width. */
  switchControl?: boolean;
  children: ReactNode;
}

/** Geometry of one labelled setting on a group card (SSU-14). */
export function SettingRowFrame({
  id,
  label,
  labelTitle,
  marker,
  description,
  error,
  switchControl = false,
  children,
}: SettingRowFrameProps) {
  const { highlightId } = useSettingsRowState();
  return (
    <div
      id={`setting-${id}`}
      className={cn(
        "scroll-mt-4 px-4 py-4 transition-shadow sm:px-6",
        switchControl
          ? "flex items-start justify-between gap-6"
          : "grid gap-3 [@container(min-width:40rem)]:grid-cols-[minmax(0,1fr)_20rem] [@container(min-width:40rem)]:gap-x-8",
        highlightId === id && "ring-2 ring-inset ring-ring"
      )}
    >
      {/* In two-column rows, pt-2 centers the 20px label line on the 36px control. */}
      <div
        className={cn(
          "flex min-w-0 flex-col gap-1.5",
          !switchControl && "[@container(min-width:40rem)]:pt-2"
        )}
      >
        <Label htmlFor={id} title={labelTitle} className="flex items-center gap-2 leading-5">
          {label}
          {marker}
        </Label>
        {description ? <p className="text-pretty text-sm text-muted-foreground">{description}</p> : null}
      </div>
      <div className={cn("min-w-0", switchControl && "shrink-0 pt-0.5")}>
        {children}
        {error ? <FieldError className="mt-2">{error}</FieldError> : null}
      </div>
    </div>
  );
}

interface SettingRowProps {
  id: SettingEntryId;
  switchControl?: boolean;
  hint?: ReactNode;
  children: ReactNode;
}

/** One site setting. Label and description come from the entry model (SSU-1b). */
export function SettingRow({ id, switchControl, hint, children }: SettingRowProps) {
  const { t } = useTranslation();
  const visible = useEntryVisible(id);
  const { fieldError } = useSettingsRowState();
  if (!visible) return null;

  const entry = getSettingEntry(id);
  return (
    <SettingRowFrame
      id={id}
      label={entry.labelKey && t(entry.labelKey)}
      description={entry.descriptionKey ? <>{t(entry.descriptionKey)}{hint}</> : hint}
      error={fieldError?.entryId === id ? fieldError.message : null}
      switchControl={switchControl}
    >
      {children}
    </SettingRowFrame>
  );
}

interface SettingBlockProps {
  id: SettingEntryId;
  inRowGroup?: boolean;
  children: ReactNode;
}

export function SettingBlock({ id, inRowGroup = false, children }: SettingBlockProps) {
  const { t } = useTranslation();
  const visible = useEntryVisible(id);
  const { highlightId, fieldError } = useSettingsRowState();
  if (!visible) return null;

  // List editors render indexed errors on the offending row.
  const error =
    fieldError?.entryId === id && fieldError.redirectIndex === undefined && !fieldError.classificationRule
      ? fieldError.message : null;
  const entry = inRowGroup ? getSettingEntry(id) : null;
  return (
    <div
      id={`setting-${id}`}
      className={cn(
        "min-w-0 scroll-mt-4 transition-shadow",
        inRowGroup ? "flex flex-col gap-3 px-4 py-4 sm:px-6" : "rounded-md",
        highlightId === id && (inRowGroup ? "ring-2 ring-inset ring-ring" : "ring-2 ring-ring ring-offset-2 ring-offset-background")
      )}
    >
      {entry && (
        <div className="flex flex-col gap-1.5">
          {entry.labelKey && <h4 className="text-sm font-medium leading-5">{t(entry.labelKey)}</h4>}
          {entry.descriptionKey && (
            <p className="text-pretty text-sm text-muted-foreground">{t(entry.descriptionKey)}</p>
          )}
        </div>
      )}
      {children}
      {error ? <FieldError className="mt-2">{error}</FieldError> : null}
    </div>
  );
}
