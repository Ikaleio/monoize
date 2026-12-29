import { useMemo } from "react";
import * as features from "@/features";
import { useService } from "@/lib/service";
import { useMarketplaceModels } from "@/lib/swr";

interface OfferedModels {
  ids: string[];
  /** The vendor of each model, where it is known. */
  vendors?: ReadonlyMap<string, string | null>;
  loading: boolean;
  error: unknown;
  retry: () => unknown;
}

function useMarketplaceOffer(active: boolean): OfferedModels {
  const { data, error, isLoading, mutate } = useMarketplaceModels({
    isPaused: () => !active,
  });
  const ids = useMemo(
    () => (data ?? []).map((record) => record.model_id),
    [data],
  );
  const vendors = useMemo(
    () =>
      new Map(
        (data ?? []).map((record) => [
          record.model_id,
          record.models_dev_provider ?? null,
        ]),
      ),
    [data],
  );
  return { ids, vendors, loading: isLoading, error, retry: () => mutate() };
}

function useServiceOffer(): OfferedModels {
  const { data, error, isLoading, mutate } = useService();
  return {
    ids: data?.models ?? [],
    loading: isLoading,
    error,
    retry: () => mutate(),
  };
}

/** The models that a key can be limited to. The marketplace loads them only while `active`. */
export const useOfferedModels: (active: boolean) => OfferedModels =
  features.marketplace ? useMarketplaceOffer : useServiceOffer;
