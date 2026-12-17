import * as React from "react";
import { createPortal } from "react-dom";
import { Info } from "lucide-react";
import { useTranslation } from "react-i18next";
import { MobileHeaderContext } from "@/lib/dashboard-scroll";
import { Popover, PopoverContent, PopoverTrigger } from "./popover";

import { cn } from "@/lib/utils";

export interface PageHeaderProps extends Omit<React.HTMLAttributes<HTMLDivElement>, "title"> {
  title: React.ReactNode;
  description?: React.ReactNode;
  actions?: React.ReactNode;
}

const PageHeader = React.forwardRef<HTMLDivElement, PageHeaderProps>(
  ({ className, title, description, actions, ...props }, ref) => {
    const slot = React.useContext(MobileHeaderContext);
    const { t } = useTranslation();
    if (slot) {
      return createPortal(
        <div ref={ref} className="flex h-11 min-w-0 items-center gap-1" {...props}>
          <h1
            className="line-clamp-2 min-w-0 break-words font-display text-xl font-semibold leading-5 tracking-tight max-[375px]:text-lg max-[359px]:text-base"
            title={typeof title === "string" ? title : undefined}
          >
            {title}
          </h1>
          {description && (
            <Popover>
              <PopoverTrigger asChild>
                <button
                  type="button"
                  aria-label={t("common.pageInfo")}
                  className="grid size-10 shrink-0 place-items-center rounded-md text-muted-foreground hover:bg-muted"
                >
                  <Info className="size-4" aria-hidden />
                </button>
              </PopoverTrigger>
              <PopoverContent collisionPadding={12} className="max-w-[calc(100vw-1.5rem)] text-sm">
                {description}
              </PopoverContent>
            </Popover>
          )}
          {actions && (
            <div className="ml-auto flex shrink-0 items-center gap-1 [&_button]:min-h-11 [&_button]:px-2 [&_a]:min-h-11 [&_a]:inline-flex [&_a]:items-center">
              {actions}
            </div>
          )}
        </div>,
        slot,
      );
    }
    return (
      <div
        ref={ref}
        className={cn("flex flex-wrap items-center justify-between gap-4 pb-1", className)}
        {...props}
      >
        <div className="min-w-0 flex-[1_1_16rem]">
          <h1 className="truncate font-display text-2xl font-semibold tracking-tight text-balance">
            {title}
          </h1>
          {description ? <p className="mt-1.5 text-sm text-muted-foreground">{description}</p> : null}
        </div>
        {actions ? <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div> : null}
      </div>
    );
  },
);
PageHeader.displayName = "PageHeader";

export { PageHeader };
