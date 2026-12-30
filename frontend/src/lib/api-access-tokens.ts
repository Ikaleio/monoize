import useSWR from "swr";
import { api } from "./api";

const path = "/access-tokens";

export interface AccessToken {
  id: string;
  name: string;
  prefix: string;
  read_only: boolean;
  admin: boolean;
  created_at: string;
  expires_at: string | null;
  last_used_at: string | null;
}

type CreateAccessToken = Pick<AccessToken, "name" | "read_only" | "admin"> & {
  expires_in_days: number | null;
};

export function useAccessTokens(userId: string) {
  const query = useSWR([path, userId], () => api.request<AccessToken[]>(path));

  async function create(input: CreateAccessToken) {
    // Only the metadata belongs in SWR. The secret lives in the reveal dialog.
    const { token, ...item } = await api.request<
      AccessToken & { token: string }
    >(path, {
      method: "POST",
      body: JSON.stringify(input),
    });
    void query.mutate((items = []) => [
      item,
      ...items.filter((entry) => entry.id !== item.id),
    ]);
    return token;
  }

  async function revoke(id: string) {
    const remove = (items: AccessToken[] = []) =>
      items.filter((entry) => entry.id !== id);
    await query.mutate(
      async (items) => {
        await api.request(`${path}/${encodeURIComponent(id)}`, {
          method: "DELETE",
        });
        return remove(items);
      },
      { optimisticData: remove, rollbackOnError: true },
    );
  }

  return { ...query, create, revoke };
}
