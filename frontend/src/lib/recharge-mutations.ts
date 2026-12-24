import { mutate } from "swr";
import { api } from "./api";
import type {
  RechargeOrder,
  RechargeOrdersResponse,
  PaymentChannel,
  CreatePaymentChannelInput,
  UpdatePaymentChannelInput,
} from "./recharge-types";
import { SWR_KEYS, revalidateRechargeCaches } from "./swr";

export async function refundRechargeOrderOptimistic(
  order: RechargeOrder,
  manual: boolean,
  pageKey: string,
  onError?: (error: Error) => void,
): Promise<RechargeOrder> {
  let snapshot: RechargeOrdersResponse | undefined;
  await mutate(
    pageKey,
    (current: RechargeOrdersResponse | undefined) => {
      snapshot = current;
      if (!current) return current;
      return {
        ...current,
        orders: current.orders.map((row) =>
          row.id === order.id
            ? { ...row, status: "refund_pending" as const }
            : row,
        ),
      };
    },
    false,
  );

  try {
    const refunded = await api.refundRechargeOrder(order.id, manual);
    await mutate(
      pageKey,
      (current: RechargeOrdersResponse | undefined) =>
        current && {
          ...current,
          orders: current.orders.map((row) =>
            row.id === order.id ? refunded : row,
          ),
        },
      false,
    );
    revalidateRechargeCaches();
    return refunded;
  } catch (error) {
    mutate(pageKey, snapshot, true);
    if (onError && error instanceof Error) {
      onError(error);
    }
    throw error;
  }
}

export async function createPaymentChannelOptimistic(
  input: CreatePaymentChannelInput,
  currentChannels: PaymentChannel[],
  onError?: (error: Error) => void,
) {
  const now = new Date().toISOString();
  const tempChannel: PaymentChannel = {
    id: `temp-${Date.now()}`,
    name: input.name.trim(),
    type_id: input.type_id,
    enabled: input.enabled ?? true,
    currency: input.currency,
    usd_rate: input.usd_rate,
    min_credit_usd: input.min_credit_usd ?? "1",
    max_credit_usd: input.max_credit_usd ?? "10000",
    config: {},
    sort_order: input.sort_order ?? 0,
    created_at: now,
    updated_at: now,
  };
  mutate(SWR_KEYS.PAYMENT_CHANNELS, [...currentChannels, tempChannel], false);

  try {
    const created = await api.createPaymentChannel(input);
    mutate(SWR_KEYS.PAYMENT_CHANNELS);
    mutate(SWR_KEYS.RECHARGE_CHANNELS);
    return created;
  } catch (error) {
    mutate(SWR_KEYS.PAYMENT_CHANNELS, currentChannels, false);
    if (onError && error instanceof Error) {
      onError(error);
    }
    throw error;
  }
}

export async function updatePaymentChannelOptimistic(
  id: string,
  input: UpdatePaymentChannelInput,
  currentChannels: PaymentChannel[],
  onError?: (error: Error) => void,
) {
  const optimistic = currentChannels.map((channel) =>
    channel.id === id
      ? {
          ...channel,
          name: input.name ?? channel.name,
          usd_rate: input.usd_rate ?? channel.usd_rate,
          min_credit_usd: input.min_credit_usd ?? channel.min_credit_usd,
          max_credit_usd: input.max_credit_usd ?? channel.max_credit_usd,
          enabled: input.enabled ?? channel.enabled,
          sort_order: input.sort_order ?? channel.sort_order,
          updated_at: new Date().toISOString(),
        }
      : channel,
  );
  mutate(SWR_KEYS.PAYMENT_CHANNELS, optimistic, false);

  try {
    const updated = await api.updatePaymentChannel(id, input);
    mutate(SWR_KEYS.PAYMENT_CHANNELS);
    mutate(SWR_KEYS.RECHARGE_CHANNELS);
    return updated;
  } catch (error) {
    mutate(SWR_KEYS.PAYMENT_CHANNELS, currentChannels, false);
    if (onError && error instanceof Error) {
      onError(error);
    }
    throw error;
  }
}

export async function deletePaymentChannelOptimistic(
  id: string,
  currentChannels: PaymentChannel[],
  onError?: (error: Error) => void,
) {
  mutate(
    SWR_KEYS.PAYMENT_CHANNELS,
    currentChannels.filter((channel) => channel.id !== id),
    false,
  );

  try {
    await api.deletePaymentChannel(id);
    mutate(SWR_KEYS.PAYMENT_CHANNELS);
    mutate(SWR_KEYS.RECHARGE_CHANNELS);
  } catch (error) {
    mutate(SWR_KEYS.PAYMENT_CHANNELS, currentChannels, false);
    if (onError && error instanceof Error) {
      onError(error);
    }
    throw error;
  }
}
