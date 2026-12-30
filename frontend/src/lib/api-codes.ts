import useSWR, { mutate } from "swr";
import { api } from "@/lib/api";
import { formatDate, formatDateTime } from "@/lib/format-time";
import { revalidateRechargeCaches, SWR_KEYS } from "@/lib/swr";

export function parseCodeExpiry(iso: string): Date | undefined {
  if (!iso) return undefined;
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? undefined : date;
}

export function isEndOfLocalDay(date: Date): boolean {
  return (
    date.getHours() === 23 &&
    date.getMinutes() === 59 &&
    date.getSeconds() === 59
  );
}

export function endOfLocalDayIso(date: Date): string {
  return new Date(
    date.getFullYear(),
    date.getMonth(),
    date.getDate(),
    23,
    59,
    59,
  ).toISOString();
}

/** Shows YYYY-MM-DD for local end-of-day timestamps and full local datetime for exact API timestamps. */
export function formatCodeExpiry(
  iso: string | null,
  neverLabel: string,
): string {
  if (!iso) return neverLabel;
  const date = parseCodeExpiry(iso);
  if (!date) return "—";
  return isEndOfLocalDay(date) ? formatDate(date) : formatDateTime(date);
}

export function inviteLink(code: string): string {
  const link = new URL("/login", window.location.origin);
  link.searchParams.set("invite", code);
  return link.toString();
}

export type CodeKind = "invite" | "redemption";
export const CODE_STATUSES = [
  "active",
  "used_up",
  "expired",
  "disabled",
] as const;
type CodeStatus = (typeof CODE_STATUSES)[number];

export interface GrantCode {
  id: string;
  code: string;
  note: string;
  enabled: boolean;
  status: CodeStatus;
  expires_at: string | null;
  used_count: number;
  max_uses?: number | null;
  max_users?: number;
  credit_nano_usd: string;
  credit_usd: string;
  plan_id: string | null;
  plan_name: string | null;
  plan_duration_seconds: number | null;
  group_ids?: string[];
}

export type CodeUpdate = Partial<
  Pick<GrantCode, "enabled" | "expires_at" | "note" | "max_uses" | "max_users">
>;

export interface CreateCodes extends CodeUpdate {
  count: number;
  code?: string;
  credit_usd?: string;
  plan_id?: string;
  plan_duration_seconds?: number;
  group_ids?: string[];
}

interface CodeList {
  items: GrantCode[];
  total: number;
}

interface CodeUse {
  user_id: string;
  username: string;
  created_at: string;
}

export interface Redemption {
  credit_nano_usd: string;
  credit_usd: string;
  plan: { name: string; expires_at: string } | null;
  balance_nano_usd: string;
  balance_usd: string;
}

export async function redeemCode(code: string) {
  const result = await api.request<Redemption>("/redemptions", {
    method: "POST",
    body: JSON.stringify({ code }),
  });
  revalidateRechargeCaches();
  if (result.plan) {
    void mutate(SWR_KEYS.BILLING_PLAN_SUBSCRIPTION);
    void mutate(SWR_KEYS.API_KEYS);
  }
  return result;
}

function revalidateCodeLists(kind: CodeKind, excludeKey?: string) {
  const prefix = `/dashboard/${kind}-codes?`;
  return mutate(
    (key) =>
      typeof key === "string" && key.startsWith(prefix) && key !== excludeKey,
  );
}

export async function createCodes(kind: CodeKind, input: CreateCodes) {
  const created = await api.request<GrantCode[]>(`/${kind}-codes`, {
    method: "POST",
    body: JSON.stringify(input),
  });
  void revalidateCodeLists(kind);
  return created;
}

export function useCodeUses(kind: CodeKind, id: string) {
  const path = `/${kind}-codes/${encodeURIComponent(id)}/uses`;
  return useSWR(`/dashboard${path}`, () => api.request<CodeUse[]>(path));
}

function withStatus(item: GrantCode): GrantCode {
  const limit = item.max_users ?? item.max_uses;
  if (!item.enabled) return { ...item, status: "disabled" };
  if (item.expires_at && Date.parse(item.expires_at) <= Date.now())
    return { ...item, status: "expired" };
  if (limit != null && item.used_count >= limit)
    return { ...item, status: "used_up" };
  return { ...item, status: "active" };
}

export function useCodes(
  kind: CodeKind,
  limit: number,
  offset: number,
  search: string,
  status: string,
) {
  const params = new URLSearchParams({
    limit: String(limit),
    offset: String(offset),
  });
  if (search) params.set("search", search);
  if (status !== "all") params.set("status", status);
  const path = `/${kind}-codes`;
  const url = `${path}?${params}`;
  const swrKey = `/dashboard${url}`;
  const query = useSWR(swrKey, () => api.request<CodeList>(url));

  // The server owns filtering, order and status. Refresh sibling pages/filters after the mutation.
  const change = async (id: string, patch: CodeUpdate | null) => {
    const current = query.data;
    const items = patch
      ? current?.items.map((item) =>
          item.id === id ? withStatus({ ...item, ...patch }) : item,
        )
      : current?.items.filter((item) => item.id !== id);
    const optimisticData = current &&
      items && {
        items,
        total: current.total - (current.items.length - items.length),
      };
    const target = `${path}/${encodeURIComponent(id)}`;
    const result = await query.mutate(
      async () => {
        if (!patch) {
          await api.send(target, { method: "DELETE" });
          return optimisticData;
        }
        const saved = await api.request<GrantCode>(target, {
          method: "PUT",
          body: JSON.stringify(patch),
        });
        return (
          current && {
            ...current,
            items: current.items.map((item) => (item.id === id ? saved : item)),
          }
        );
      },
      { optimisticData, rollbackOnError: true },
    );
    void revalidateCodeLists(kind, swrKey);
    return result;
  };

  return { ...query, change };
}
