import type { TFunction } from "i18next";
import type { ProviderForm } from "./shared";

/** What the server would reject: a path is names joined by dots, without wildcards. */
export function forwardingErrors(
  { allowed, blocked }: ProviderForm["forwarding"],
  t: TFunction,
) {
  return Object.entries({ allowed, blocked }).flatMap(([list, paths]) => {
    const path = paths.find(
      (path) =>
        /[*?]/.test(path) ||
        path.split(".").some((name) => !name || name.trim() !== name),
    );
    const nested =
      list === "allowed" ? paths.find((path) => path.includes(".")) : undefined;
    if (!path && !nested) return [];
    const message = path
      ? t("providers.editor.forwardPathInvalid", { path })
      : t("providers.editor.forwardPathNested", {
          path: nested,
          root: nested?.split(".")[0],
        });
    return [{ key: `protocol-${list}`, section: "protocol" as const, message }];
  });
}

export function forwardingSummary(
  { allowed, blocked, fallback }: ProviderForm["forwarding"],
  t: TFunction,
) {
  const count = allowed.length + blocked.length + Number(fallback);
  return count
    ? t("providers.editor.forwardExceptions", { count })
    : t("providers.editor.forwardDefault");
}
