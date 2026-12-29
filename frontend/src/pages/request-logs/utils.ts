import { formatCacheHitRate } from '@/lib/live-usage'
import type { Provider } from '@/lib/api'
import type { RequestLog, RequestLogTriedProvider } from '@/lib/request-log-types'
import { formatNanoUsd, isSignedIntegerString } from '@/lib/exact-decimal'

type TimingValue = number | string | null | undefined

export type TpsBasis = {
	value: number
	tokens: number
	windowMs: number
}

export type BillingValueDimension =
	| 'usageClass'
	| 'unit'
	| 'toolUnit'
	| 'modality'
	| 'cacheTtl'
	| 'contextTier'
	| 'serviceTier'

const BILLING_VALUE_TRANSLATION_KEYS: Record<
	BillingValueDimension,
	Record<string, string>
> = {
	usageClass: {
		input_uncached: 'requestLogs.billingUsageInputUncached',
		input_cached: 'requestLogs.billingUsageInputCached',
		cache_read: 'requestLogs.billingUsageCacheRead',
		cache_write: 'requestLogs.billingUsageCacheWrite',
		cache_write_5m: 'requestLogs.billingUsageCacheWrite5m',
		cache_write_1h: 'requestLogs.billingUsageCacheWrite1h',
		cache_write_30m: 'requestLogs.billingUsageCacheWrite30m',
		cache_write_12h: 'requestLogs.billingUsageCacheWrite12h',
		output: 'requestLogs.billingUsageOutput',
		reasoning_output: 'requestLogs.billingUsageReasoningOutput',
		per_request: 'requestLogs.billingUsagePerRequest',
		web_search: 'requestLogs.billingUsageWebSearch',
		file_search_tool_call: 'requestLogs.billingUsageFileSearch',
		x_search: 'requestLogs.billingUsageXSearch',
		code_execution: 'requestLogs.billingUsageCodeExecution',
		code_execution_duration: 'requestLogs.billingUsageCodeExecutionDuration',
		code_interpreter_duration: 'requestLogs.billingUsageCodeExecutionDuration'
	},
	unit: {
		token: 'requestLogs.billingUnitToken',
		call: 'requestLogs.billingUnitCall',
		request: 'requestLogs.billingUnitRequest',
		billed_minute: 'requestLogs.billingUnitBilledMinute'
	},
	// model-pricing.spec.md MP-T2 tool price unit kinds.
	toolUnit: {
		'1k_calls': 'requestLogs.billingUnitPer1kCalls',
		minute: 'requestLogs.billingUnitPerMinute',
		session: 'requestLogs.billingUnitPerSession',
		image: 'requestLogs.billingUnitPerImage'
	},
	modality: {
		text: 'requestLogs.billingModalityText',
		image: 'requestLogs.billingModalityImage',
		audio: 'requestLogs.billingModalityAudio',
		video: 'requestLogs.billingModalityVideo'
	},
	cacheTtl: {
		'5m': 'requestLogs.billingCacheTtl5m',
		'1h': 'requestLogs.billingCacheTtl1h'
	},
	contextTier: {
		default: 'requestLogs.billingTierDefault',
		short: 'requestLogs.billingContextShort',
		long: 'requestLogs.billingContextLong'
	},
	serviceTier: {
		default: 'requestLogs.billingTierDefault',
		standard: 'requestLogs.billingServiceStandard',
		priority: 'requestLogs.billingServicePriority',
		flex: 'requestLogs.billingServiceFlex',
		batch: 'requestLogs.billingServiceBatch'
	}
}

export type JsonObject = Record<string, unknown>

export function asObject(value: unknown): JsonObject | null {
	if (value && typeof value === 'object' && !Array.isArray(value)) {
		return value as JsonObject
	}
	return null
}

export function readNumber(value: unknown): number | null {
	if (typeof value === 'number' && Number.isFinite(value)) return value
	if (typeof value === 'string') {
		const parsed = Number(value)
		return Number.isFinite(parsed) ? parsed : null
	}
	return null
}

export function readTokenCount(obj: JsonObject | null, key: string): number | null {
	if (!obj) return null
	return readNumber(obj[key])
}

export function readNanoString(obj: JsonObject | null, key: string): string | null {
	if (!obj) return null
	const raw = obj[key]
	if (typeof raw === 'string' && raw.trim() !== '') return raw
	return null
}

function parseTimingMs(value: TimingValue): number | null {
	if (typeof value === 'number') {
		return Number.isFinite(value) && value >= 0 ? value : null
	}

	if (typeof value === 'string') {
		const trimmed = value.trim()
		if (!trimmed) return null

		const parsed = Number(trimmed)
		return Number.isFinite(parsed) && parsed >= 0 ? parsed : null
	}

	return null
}

function tpsFromBasis(tokens: number | null, windowMs: number | null): TpsBasis | null {
	if (tokens == null || tokens <= 0 || windowMs == null || windowMs <= 0) {
		return null
	}
	return {
		value: tokens / (windowMs / 1000),
		tokens,
		windowMs
	}
}

/** FL4a-1: the total output token count for the TPS numerator. */
function totalOutputTokens(log: RequestLog): number | null {
	const usageOutput = asObject(asObject(log.usage)?.output)
	return readTokenCount(usageOutput, 'total_tokens') ?? log.tokens?.output ?? null
}

/** Older streams have no token timestamp; only the TPS window falls back to the first byte. */
export function computeTps(log: RequestLog): TpsBasis | null {
	const durationMs = getDurationMs(log)
	const startMs = getTtftMs(log) ?? getTtfbMs(log)
	const windowMs =
		log.is_stream && durationMs != null && startMs != null && durationMs > startMs ?
			durationMs - startMs
		:	durationMs
	return tpsFromBasis(totalOutputTokens(log), windowMs)
}

export function billingValueTranslationKey(
	dimension: BillingValueDimension,
	value: string
): string | null {
	return BILLING_VALUE_TRANSLATION_KEYS[dimension][value] ?? null
}

export function getDurationMs(log: RequestLog): number | null {
	return parseTimingMs(log.timing?.duration_ms)
}

export function getTtftMs(log: RequestLog): number | null {
	return parseTimingMs(log.timing?.ttft_ms ?? log.timing?.first_token_ms)
}

export function getTtfbMs(log: RequestLog): number | null {
	return parseTimingMs(log.timing?.ttfb_ms)
}

export function formatCost(nanoUsd: string | null | undefined): string {
	if (nanoUsd == null) return '-'
	if (!isSignedIntegerString(nanoUsd)) return '-'
	return formatNanoUsd(nanoUsd, 6)
}

export function formatCachePercentage(
	cachedTokens: number | null | undefined,
	totalTokens: number | null | undefined
): string | null {
	if (
		cachedTokens == null ||
		!Number.isFinite(cachedTokens) ||
		cachedTokens <= 0 ||
		totalTokens == null ||
		!Number.isFinite(totalTokens) ||
		totalTokens <= 0
	) {
		return null
	}

	return formatCacheHitRate(cachedTokens / totalTokens)
}

export function formatDuration(ms: number | null | undefined): string | null {
	if (ms == null) return null
	if (ms < 1000) return `${ms}ms`
	return `${(ms / 1000).toFixed(2)}s`
}

const RETRY_CHAIN_SEPARATOR = ' → '

function nonempty(value: string | null | undefined): string | null {
	const trimmed = value?.trim()
	return trimmed ? trimmed : null
}

function readableRouteName(
	providerName: string | null | undefined,
	channelName: string | null | undefined
): string | null {
	const names = [nonempty(providerName), nonempty(channelName)].filter(
		(value): value is string => value != null
	)
	return names.length > 0 ? names.join('/') : null
}

export function triedProvidersOf(log: RequestLog): RequestLogTriedProvider[] {
	const raw = log.tried_providers as unknown
	if (Array.isArray(raw)) {
		return raw
	}
	if (typeof raw === 'string' && raw.trim()) {
		try {
			const parsed = JSON.parse(raw) as unknown
			return Array.isArray(parsed) ? (parsed as RequestLogTriedProvider[]) : []
		} catch {
			return []
		}
	}
	return []
}

export type RetryHopIdentity = {
	provider_id?: string | null
	channel_id?: string | null
	provider_name?: string | null
	channel_name?: string | null
}

function affinityTargetKey(
	providerId: string | null | undefined,
	channelId: string | null | undefined
): string | null {
	const provider = nonempty(providerId)
	const channel = nonempty(channelId)
	return provider && channel ? `${provider}/${channel}` : null
}

export function readableAffinityTarget(
	log: RequestLog,
	knownTargets: ReadonlyMap<string, string>
): string | null {
	const target = nonempty(log.affinity?.target)
	return target ? resolveRouteName(log, knownTargets, target) : null
}

/** Readable `provider/channel` names by `provider_id/channel_id`. */
export function routeNames(providers: Provider[] | undefined): Map<string, string> {
	const names = new Map<string, string>()
	for (const provider of providers ?? []) {
		for (const channel of provider.channels ?? []) {
			const name = readableRouteName(provider.name, channel.name)
			if (name) names.set(`${provider.id}/${channel.id}`, name)
		}
	}
	return names
}

/**
 * FL9b name resolution for one `provider_id/channel_id` identity: current admin
 * Provider list, then the row's terminal names, then `tried_providers` snapshots.
 */
export function readableRoute(
	log: RequestLog | undefined,
	knownTargets: ReadonlyMap<string, string>,
	providerId: string | null | undefined,
	channelId: string | null | undefined
): string | null {
	const target = affinityTargetKey(providerId, channelId)
	return target ? resolveRouteName(log, knownTargets, target) : null
}

function resolveRouteName(
	log: RequestLog | undefined,
	knownTargets: ReadonlyMap<string, string>,
	target: string
): string | null {
	const knownName = nonempty(knownTargets.get(target))
	if (knownName) return knownName
	if (!log) return null

	const terminalKey = affinityTargetKey(log.provider?.id, log.channel?.id)
	if (terminalKey === target) {
		const terminalName = readableRouteName(log.provider?.name, log.channel?.name)
		if (terminalName) return terminalName
	}

	for (const attempt of triedProvidersOf(log)) {
		if (affinityTargetKey(attempt.provider_id, attempt.channel_id) !== target) continue
		const attemptName = readableRouteName(attempt.provider_name, attempt.channel_name)
		if (attemptName) return attemptName
	}

	return null
}

export function hopDisplayLabel(hop: RetryHopIdentity): string {
	return (
		nonempty(hop.channel_name) ||
		nonempty(hop.provider_name) ||
		nonempty(hop.channel_id) ||
		nonempty(hop.provider_id) ||
		''
	)
}

function hopIdentityKey(providerId: string | null | undefined, channelId: string | null | undefined): string {
	return `${providerId ?? ''}\0${channelId ?? ''}`
}

export function compactRetryChainLabels(log: RequestLog): string[] | null {
	const hops: string[] = []
	const seen = new Set<string>()
	const push = (key: string, label: string) => {
		if (!label || seen.has(key)) return
		seen.add(key)
		hops.push(label)
	}
	for (const tried of triedProvidersOf(log)) {
		push(hopIdentityKey(tried.provider_id, tried.channel_id), hopDisplayLabel(tried))
	}
	if (log.provider.id || log.channel.id) {
		push(
			hopIdentityKey(log.provider.id, log.channel.id),
			hopDisplayLabel({
				provider_id: log.provider.id,
				channel_id: log.channel.id,
				provider_name: log.provider.name,
				channel_name: log.channel.name
			})
		)
	}
	return hops.length >= 2 ? hops : null
}

export function formatRetryChain(labels: string[]): string {
	return labels.join(RETRY_CHAIN_SEPARATOR)
}

export type RetryAttemptRow = {
	label: string
	error: string | null
	upstreamStatus: number | null
	durationMs: number | null
	outcome: 'failed' | 'served'
}

export function retryAttemptRows(log: RequestLog): RetryAttemptRow[] {
	const tried = triedProvidersOf(log)
	const rows: RetryAttemptRow[] = tried.map((entry: RequestLogTriedProvider) => ({
		label:
			hopDisplayLabel(entry) || `${entry.provider_id}/${entry.channel_id}`,
		error: entry.error || null,
		upstreamStatus: entry.upstream_status ?? null,
		durationMs: readNumber(entry.duration_ms),
		outcome: 'failed'
	}))
	const terminalLabel = hopDisplayLabel({
		provider_id: log.provider.id,
		channel_id: log.channel.id,
		provider_name: log.provider.name,
		channel_name: log.channel.name
	})
	if (!terminalLabel || (!log.provider.id && !log.channel.id)) {
		return rows
	}
	const terminalKey = hopIdentityKey(log.provider.id, log.channel.id)
	const lastTried = tried.at(-1)
	const lastTriedKey = lastTried
		? hopIdentityKey(lastTried.provider_id, lastTried.channel_id)
		: null
	if (log.status === 'error' && lastTriedKey === terminalKey) {
		return rows
	}
	if (
		log.status === 'success' ||
		log.status === 'client_gone' ||
		lastTriedKey !== terminalKey
	) {
		rows.push({
			label: terminalLabel,
			error: log.status === 'error' ? log.error.message ?? null : null,
			upstreamStatus: log.status === 'error' ? log.error.http_status ?? null : null,
			durationMs: null,
			outcome: log.status === 'error' ? 'failed' : 'served'
		})
	}
	return rows
}

// FL9c: equality ignores ASCII case only, matching request-log storage (RL1l).
export function sameAsciiModelName(left: string, right: string): boolean {
	const a = left.trim()
	const b = right.trim()
	if (a.length !== b.length) return false
	for (let i = 0; i < a.length; i += 1) {
		const leftCode = a.charCodeAt(i)
		const rightCode = b.charCodeAt(i)
		const leftAscii = leftCode >= 65 && leftCode <= 90 ? leftCode + 32 : leftCode
		const rightAscii = rightCode >= 65 && rightCode <= 90 ? rightCode + 32 : rightCode
		if (leftAscii !== rightAscii) return false
	}
	return true
}

/** One status label and palette for the compact summary, detail and filter. */
export function logStatus(status: string, t: (key: string) => string) {
  switch (status) {
    case "success": return { label: t("requestLogs.success"), color: "bg-success" };
    case "pending": return { label: t("requestLogs.pending"), color: "bg-info" };
    case "client_gone": return { label: t("requestLogs.clientGone"), color: "bg-warning" };
    case "error": return { label: t("requestLogs.error"), color: "bg-destructive" };
    default: return { label: status, color: "bg-muted-foreground" };
  }
}

/** Adds live rows to a buffer. A running request reports often, so only its latest row stays. */
export function bufferLiveLogs(buffer: RequestLog[], logs: RequestLog[]): RequestLog[] {
	const updated = new Set(logs.map(log => log.request_id))
	return [
		...buffer.filter(log => log.status !== 'pending' || !updated.has(log.request_id)),
		...logs
	]
}

export function readOutputTotal(log: RequestLog): number | null {
	const output = asObject(asObject(log.usage)?.output)
	return readTokenCount(output, 'total_tokens') ?? log.tokens?.output ?? null
}

const tokenNumber = new Intl.NumberFormat('en-US')

export function formatTokenCount(value: number | null | undefined) {
	return value == null ? '-' : tokenNumber.format(value)
}

/** The model the client asked for, when a redirect replaced it. */
export function requestedModel({ usage }: RequestLog): string | null {
  const name = usage?.requested_model;
  return typeof name === "string" ? name : null;
}
