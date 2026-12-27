import useSWR, { mutate } from "swr";
import { API_BASE, api } from "./api";
import type {
  CaptureDetail,
  CapturePin,
  CaptureTarget,
} from "./request-capture-types";
import { SWR_KEYS } from "./swr";

function capturePath(
  { requestId, id, userId }: CaptureTarget,
  action: string,
  extra?: Record<string, string>,
) {
  const params = new URLSearchParams({ id, user_id: userId, ...extra });
  return `/request-captures/${encodeURIComponent(requestId)}/${action}?${params}`;
}

export function captureDownloadUrl(target: CaptureTarget) {
  return `${API_BASE}${capturePath(target, "download")}`;
}

/** The whole text that a clip stands for. */
export async function loadCaptureText(target: CaptureTarget, ref: string) {
  const response = await api.send(capturePath(target, "text", { ref }));
  return response.text();
}

function captureKey(requestId: string, userId: string | null) {
  return [SWR_KEYS.REQUEST_LOGS, "capture", requestId, userId];
}

/** A recording never changes, and it is gone for good once the server denies it. */
export function useRequestCapture(requestId: string, userId: string | null) {
  const query = userId ? `?${new URLSearchParams({ user_id: userId })}` : "";
  return useSWR<CaptureDetail>(
    captureKey(requestId, userId),
    () =>
      api.request(`/request-captures/${encodeURIComponent(requestId)}${query}`),
    {
      revalidateOnFocus: false,
      revalidateOnReconnect: false,
      shouldRetryOnError: false,
    },
  );
}

/** `userId` is the one that `useRequestCapture` was called with. */
export async function pinRequestCapture(
  target: CaptureTarget,
  userId: string | null,
  pinned: boolean,
) {
  await mutate<CaptureDetail | undefined, CapturePin>(
    captureKey(target.requestId, userId),
    api.request<CapturePin>(capturePath(target, "pin"), {
      method: "PUT",
      body: JSON.stringify({ pinned }),
    }),
    {
      optimisticData: (current) =>
        current && { ...current, pinned, expires_at: null },
      populateCache: (result, current) => current && { ...current, ...result },
      rollbackOnError: true,
      revalidate: false,
    },
  );
}
