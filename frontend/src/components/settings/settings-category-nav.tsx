import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";

import { LayoutGroup, SharedTabIndicator } from "@/components/ui/motion";
import { StatusDot } from "@/components/ui/status";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useMediaQuery } from "@/hooks/use-media-query";
import { useReducedMotionPreference } from "@/hooks/use-reduced-motion";
import { SETTINGS_CATEGORIES, SETTINGS_SECTIONS, type SettingsCategoryId } from "./settings-categories";

const SECTIONS = SETTINGS_SECTIONS.map((section) => ({
  ...section,
  categories: SETTINGS_CATEGORIES.filter((category) => category.section === section.id),
})).filter((section) => section.categories.length > 0);
// One section needs no heading to set it apart.
const titled = SECTIONS.length > 1;

interface SettingsCategoryNavProps {
  activeId: SettingsCategoryId;
  /** Match counts per category while searching; `null` in browse mode. */
  matchCounts: ReadonlyMap<SettingsCategoryId, number> | null;
  /** Categories that contain an error; each shows a status dot (SSU-6). */
  errorCategories: ReadonlySet<SettingsCategoryId>;
  onSelect: (id: SettingsCategoryId) => void;
}

/** Phones pick a category from a list. */
function CategoryPicker({ activeId, matchCounts, errorCategories, onSelect }: SettingsCategoryNavProps) {
  const { t } = useTranslation();
  const searching = matchCounts !== null;
  return (
    <Select value={searching ? "" : activeId} onValueChange={(id) => onSelect(id as SettingsCategoryId)}>
      <SelectTrigger aria-label={t("settings.categoryRailLabel")}>
        <SelectValue placeholder={t("settings.categoryRailLabel")} />
      </SelectTrigger>
      <SelectContent>
        {SECTIONS.map((section) => (
          <SelectGroup key={section.id}>
            <SelectLabel>{t(section.titleKey)}</SelectLabel>
            {section.categories.map(({ id, titleKey }) => (
              <SelectItem key={id} value={id} disabled={searching && !matchCounts.has(id)}>
                {t(titleKey)}
                {searching && " · " + (matchCounts.get(id) ?? 0)}
                {errorCategories.has(id) && (
                  <span className="ml-2 text-error-foreground">{t("settings.categoryHasError")}</span>
                )}
              </SelectItem>
            ))}
          </SelectGroup>
        ))}
      </SelectContent>
    </Select>
  );
}

/**
 * Category navigation (SSU-6), grouped by section. A vertical list inside a settings body of at least
 * 56rem, a scrolling row on tablets and a picker on phones.
 */
export function SettingsCategoryNav({
  activeId,
  matchCounts,
  errorCategories,
  onSelect,
}: SettingsCategoryNavProps) {
  const { t } = useTranslation();
  const reduceMotion = useReducedMotionPreference();
  const listRef = useRef<HTMLDivElement>(null);
  const compact = useMediaQuery("(max-width: 767px)");
  const searching = matchCounts !== null;
  const firstMatchId = matchCounts
    ? SETTINGS_CATEGORIES.find((category) => matchCounts.has(category.id))?.id
    : undefined;
  const revealId = searching ? firstMatchId : activeId;

  useEffect(() => {
    const list = listRef.current;
    // The row scrolls sideways; the vertical list scrolls only in a low window.
    if (
      !list ||
      !revealId ||
      (list.scrollWidth <= list.clientWidth && list.scrollHeight <= list.clientHeight)
    )
      return;
    list.querySelector(`[data-category="${revealId}"]`)?.scrollIntoView({
      behavior: reduceMotion ? "auto" : "smooth",
      block: "nearest",
      inline: "nearest",
    });
  }, [revealId, reduceMotion, compact]);

  if (compact) {
    return (
      <CategoryPicker
        activeId={activeId}
        matchCounts={matchCounts}
        errorCategories={errorCategories}
        onSelect={onSelect}
      />
    );
  }

  return (
    <nav aria-label={t("settings.categoryRailLabel")} className="min-w-0">
      <LayoutGroup id="settings-category-nav">
        <div
          ref={listRef}
          className="flex gap-1 overflow-x-auto [@container(min-width:56rem)]:max-h-[calc(100dvh-10rem)] [@container(min-width:56rem)]:flex-col [@container(min-width:56rem)]:gap-4 [@container(min-width:56rem)]:overflow-y-auto"
        >
          {SECTIONS.map((section) => (
            <div key={section.id} className="shrink-0">
              {titled && (
                <p
                  id={`settings-section-${section.id}`}
                  className="hidden px-3 pb-1.5 text-xs font-medium text-muted-foreground [@container(min-width:56rem)]:block"
                >
                  {t(section.titleKey)}
                </p>
              )}
              <ul
                aria-labelledby={titled ? `settings-section-${section.id}` : undefined}
                className="flex gap-1 [@container(min-width:56rem)]:flex-col"
              >
                {section.categories.map((category) => {
                  const count = matchCounts?.get(category.id) ?? 0;
                  const current = !searching && category.id === activeId;
                  return (
                    <li key={category.id} className="shrink-0">
                      <button
                        type="button"
                        data-category={category.id}
                        aria-current={current ? "true" : undefined}
                        disabled={searching && count === 0}
                        onClick={() => onSelect(category.id)}
                        className="relative flex h-11 w-full items-center justify-between gap-3 whitespace-nowrap rounded-md px-3 text-left text-sm text-muted-foreground transition-colors hover:bg-muted/50 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50 aria-[current=true]:font-medium aria-[current=true]:text-foreground sm:h-9"
                      >
                        {current ? (
                          <SharedTabIndicator
                            layoutId="settings-category-indicator"
                            className="absolute inset-0 rounded-md bg-accent"
                          />
                        ) : null}
                        <span className="relative flex min-w-0 items-center gap-2">
                          {t(category.titleKey)}
                          {errorCategories.has(category.id) ? (
                            <>
                              <StatusDot variant="destructive" aria-hidden="true" />
                              <span className="sr-only">{t("settings.categoryHasError")}</span>
                            </>
                          ) : null}
                        </span>
                        {searching ? (
                          <span className="relative tabular-nums text-muted-foreground">
                            <span aria-hidden="true">{count}</span>
                            <span className="sr-only">{t("settings.searchResultCount", { count })}</span>
                          </span>
                        ) : null}
                      </button>
                    </li>
                  );
                })}
              </ul>
            </div>
          ))}
        </div>
      </LayoutGroup>
    </nav>
  );
}
