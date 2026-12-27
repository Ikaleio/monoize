import useSWR from "swr";
import { loadCaptureText } from "@/lib/request-captures";
import { useCaptureTarget } from "./use-capture-view";

/** The whole text behind a clip. Loads nothing while `ref` is null, and each text only once. */
export function useClipText(ref: string | null) {
  const target = useCaptureTarget();
  return useSWR(
    ref === null ? null : ["capture-text", target.id, ref],
    () => loadCaptureText(target, ref!),
    {
      revalidateIfStale: false,
      revalidateOnFocus: false,
      revalidateOnReconnect: false,
      shouldRetryOnError: false,
    },
  );
}
