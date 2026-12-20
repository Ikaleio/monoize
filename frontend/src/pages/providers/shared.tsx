import type { ComponentType } from 'react'
import type { TFunction } from 'i18next'
import { Anthropic, Google, OpenAI, OpenRouter } from '@lobehub/icons'
import { Box, ListChecks } from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import { StatusBadge, StatusDot } from '@/components/ui/status'
import type { CapabilityPatchDraft } from '@/lib/capabilities'
import type {
	AffinityFailbackMode,
	ChannelModelOverride,
	ChatDialect,
	ModelPriceRecord,
	MonoizeChannel,
	Provider,
	RequestPolicies,
	ProviderType,
	TransformRuleConfig
} from '@/lib/api'
import type { ResponsesNamedStreams, ResponsesOptions } from '@/lib/responses-policy'

export function SectionHeading({ title, description }: { title: string; description: string }) {
	return (
		<div>
			<h3 className='text-lg font-semibold'>{title}</h3>
			<p className='mt-1 text-sm text-muted-foreground'>{description}</p>
		</div>
	)
}

export type ModelRow = {
	model: string
	redirect: string
}

export type ChannelRow = {
	id: string
	name: string
	provider_type: ProviderType
	base_url: string
	api_key: string
	weight: number
	enabled: boolean
	models: ModelRow[]
	passive_failure_count_threshold_override: number | null
	passive_cooldown_seconds_override: number | null
	passive_window_seconds_override: number | null
	passive_rate_limit_cooldown_seconds_override: number | null
	honor_rate_limit_override: boolean | null
	active_probe_interval_seconds_override: number | null
	active_probe_success_threshold_override: number | null
	active_probe_model_override: string
	active_probe_stream_override: boolean | null
	affinity_enabled_override: boolean | null
	affinity_idle_ttl_seconds_override: number | null
	affinity_failback_mode_override: AffinityFailbackMode | null
	affinity_failback_delay_seconds_override: number | null
	proxy_url: string
	extra_headers: string
	session_affinity_auto: boolean | null
	websocket_supported: boolean | null
	responses: ResponsesDraft
	chat_dialect: ChatDialect | null
	model_overrides: ModelOverrideRow[]
}

/** One `ChannelModelOverride` while it is edited; an empty pattern means every model. */
export type ModelOverrideRow = {
	/** Stable client-side identity for React keys and control ids; never sent. */
	key: string
	pattern: string
	api_type?: ProviderType
	chat_dialect?: ChatDialect
	responses: ResponsesDraft
	capabilities: CapabilityPatchDraft
}

export type ResponsesDraft = Required<ResponsesOptions> | null

export const MAX_WARM_CONNECTIONS = 256
export const MAX_STREAMS_PER_CONNECTION = 128
export const DEFAULT_STORE_TTL_SECONDS = 2_592_000
export const MAX_STORE_TTL_SECONDS = 31_536_000

export const DEFAULT_RESPONSES: Required<ResponsesOptions> = {
	dialect: 'standard',
	transport: 'follow',
	multiplex: null,
	continuation: null,
	fork: null,
	auto_prefix: false,
	min_warm_connections: 0,
	named_streams: 'anonymize',
	max_named_streams: 32,
	max_active_streams: 16,
	store_continuation: false,
	store_ttl_seconds: null
}
export const responseOptionKeys = Object.keys(DEFAULT_RESPONSES) as (keyof ResponsesOptions)[]

/**
 * The option that restricts named-stream policies: `Http` allows only `anonymize`;
 * `Codex` and `Multiplex` forbid `preserve`. Mirrors backend validation order.
 */
export type NamedStreamsLimit = 'Http' | 'Codex' | 'Multiplex' | null

export function namedStreamsLimit(options: Required<ResponsesOptions>): NamedStreamsLimit {
	if (options.transport === 'http') return 'Http'
	if (options.dialect === 'codex') return 'Codex'
	return options.multiplex === false ? 'Multiplex' : null
}

export function namedStreamsAllowed(policy: ResponsesNamedStreams, limit: NamedStreamsLimit): boolean {
	return policy === 'anonymize' || !limit || (limit !== 'Http' && policy === 'reject')
}

/** Keep a stable field order for dirty checks and send an explicit reset for defaults. */
export function responsesDraft(value?: ResponsesOptions | null, base = DEFAULT_RESPONSES): ResponsesDraft {
	if (!value) return null
	const next = { ...base, ...value }
	return responseOptionKeys.some(key => next[key] !== DEFAULT_RESPONSES[key]) ? next : null
}

export function responsesEqual(left: ResponsesDraft, right: ResponsesDraft): boolean {
	if (left === right) return true
	if (!left || !right) return false
	return responseOptionKeys.every(key => left[key] === right[key])
}

/**
 * Serialize a Channel's `responses` policy while preserving backend omit-vs-null semantics:
 * - non-Responses channel: omit (`undefined`)
 * - unchanged existing Responses channel: omit (`undefined`) so the server keeps stored options
 * - changed to defaults on an existing Responses channel: `null` to explicitly clear stored options
 * - customized options: send the complete normalized object (including explicit `min_warm_connections: 0`)
 */
export function channelResponsesInput(
	channel: Pick<ChannelRow, 'id' | 'provider_type' | 'responses'>,
	original?: Pick<ChannelRow, 'id' | 'provider_type' | 'responses'>
): ResponsesOptions | null | undefined {
	if (channel.provider_type !== 'responses') return undefined
	const hadResponsesChannel = Boolean(channel.id) && original?.provider_type === 'responses'
	if (hadResponsesChannel) {
		if (responsesEqual(channel.responses, original?.responses ?? null)) return undefined
		return channel.responses
	}
	return channel.responses ?? undefined
}

export type ResponsesValidationCode =
	| 'invalidCodex'
	| 'invalidHttp'
	| 'invalidFork'
	| 'invalidPrefix'
	| 'invalidWarmConnectionsRange'
	| 'invalidWarmConnectionsCodex'
	| 'invalidWarmConnectionsHttp'
	| 'invalidNamedStreamsHttp'
	| 'invalidNamedStreamsCodex'
	| 'invalidNamedStreamsMultiplex'
	| 'invalidStreamLimitRange'
	| 'invalidStreamLimitsUnsupported'
	| 'invalidMaxActiveStreams'
	| 'invalidStoreCodex'
	| 'invalidStoreTtl'

export type ResponsesValidationIssue = {
	field: keyof ResponsesOptions
	code: ResponsesValidationCode
}

export function validateResponsesOptions(options: ResponsesDraft): ResponsesValidationIssue[] {
	if (!options) return []
	const issues: ResponsesValidationIssue[] = []
	const { dialect, transport, multiplex, continuation, fork, auto_prefix, min_warm_connections, named_streams } =
		options
	const { store_continuation, store_ttl_seconds } = options
	if (dialect === 'codex' && (multiplex || fork)) {
		issues.push({ field: 'dialect', code: 'invalidCodex' })
	}
	if (transport === 'http' && (multiplex || continuation || fork || auto_prefix)) {
		issues.push({ field: 'transport', code: 'invalidHttp' })
	}
	if (fork && (!multiplex || continuation === false)) {
		issues.push({ field: 'fork', code: 'invalidFork' })
	}
	if (auto_prefix && continuation === false) {
		issues.push({ field: 'auto_prefix', code: 'invalidPrefix' })
	}
	if (
		!Number.isInteger(min_warm_connections) ||
		min_warm_connections < 0 ||
		min_warm_connections > MAX_WARM_CONNECTIONS
	) {
		issues.push({ field: 'min_warm_connections', code: 'invalidWarmConnectionsRange' })
	} else if (min_warm_connections > 0) {
		if (dialect === 'codex') {
			issues.push({ field: 'min_warm_connections', code: 'invalidWarmConnectionsCodex' })
		} else if (transport === 'http') {
			issues.push({ field: 'min_warm_connections', code: 'invalidWarmConnectionsHttp' })
		}
	}
	const namedLimit = namedStreamsLimit(options)
	if (namedLimit && !namedStreamsAllowed(named_streams, namedLimit)) {
		issues.push({ field: 'named_streams', code: `invalidNamedStreams${namedLimit}` })
	}
	for (const field of ['max_named_streams', 'max_active_streams'] as const) {
		const limit = options[field]
		if (!Number.isInteger(limit) || limit < 1 || limit > MAX_STREAMS_PER_CONNECTION) {
			issues.push({ field, code: 'invalidStreamLimitRange' })
		} else if (dialect === 'codex' || transport === 'http') {
			if (limit !== DEFAULT_RESPONSES[field]) issues.push({ field, code: 'invalidStreamLimitsUnsupported' })
		} else if (field === 'max_active_streams' && limit > options.max_named_streams) {
			issues.push({ field, code: 'invalidMaxActiveStreams' })
		}
	}
	if (dialect === 'codex' && store_continuation) {
		issues.push({ field: 'store_continuation', code: 'invalidStoreCodex' })
	}
	if (
		store_ttl_seconds !== null &&
		(!Number.isInteger(store_ttl_seconds) || store_ttl_seconds < 1 || store_ttl_seconds > MAX_STORE_TTL_SECONDS)
	) {
		issues.push({ field: 'store_ttl_seconds', code: 'invalidStoreTtl' })
	}
	return issues
}

export type ProviderForm = RequestPolicies & {
	id?: string
	name: string
	enabled: boolean
	max_retries: number
	channel_max_retries: number
	channel_retry_interval_ms: number
	circuit_breaker_enabled: boolean
	per_model_circuit_break: boolean
	honor_rate_limit_override: boolean | null
	active_probe_interval_seconds_override: number | null
	active_probe_success_threshold_override: number | null
	active_probe_model_override: string
	active_probe_stream_override: boolean | null
	request_timeout_ms_override: number | null
	extra_fields_whitelist: string[]
	strip_cross_protocol_nested_extra: boolean | null
	allow_free_when_unpriced_override: boolean | null
	allow_free_when_missing_usage_override: boolean | null
	group_ids: string[]
	priority?: number
	channels: ChannelRow[]
	transforms: TransformRuleConfig[]
}

export const PROVIDER_TYPE_CONFIG: Record<
	ProviderType,
	{ label: string; path: string; icon: ComponentType<{ className?: string }> }
> = {
	chat_completion: { label: 'Chat Completion', path: '/v1/chat/completions', icon: OpenAI },
	responses: { label: 'Responses', path: '/v1/responses', icon: OpenAI },
	messages: { label: 'Messages', path: '/v1/messages', icon: Anthropic },
	gemini: { label: 'Gemini', path: '/v1beta/models/{model}:generateContent', icon: Google },
	openai_image: { label: 'OpenAI Image', path: '/v1/images/generations', icon: OpenAI },
	openrouter_image: { label: 'OpenRouter Image', path: '/v1/images', icon: OpenRouter },
	replicate: { label: 'Replicate', path: '/v1/replicate/predictions', icon: Box },
	system_one: { label: 'System One', path: '/v1/systemone', icon: ListChecks },
	openai_decisions: { label: 'OpenAI Decisions', path: '/v1/decisions', icon: OpenAI }
}

export const CHAT_DIALECTS: ChatDialect[] = ['generic', 'openai', 'deepseek', 'openrouter', 'vercel']

export const PROVIDER_CHANNEL_OVERVIEW_ROW_HEIGHT = 40
export const DEFAULT_REASONING_SUFFIX_MAP: Record<string, string> = {
	'-thinking': 'high',
	'-reasoning': 'high',
	'-nothinking': 'none'
}

const BUILTIN_REASONING_SUFFIXES = ['-none', '-minimum', '-low', '-medium', '-high', '-xhigh', '-max']
const OPENAI_COMPACT_PRICING_SUFFIX = '-openai-compact'

let modelOverrideKeySeq = 0

export function modelOverrideRow(entry: ChannelModelOverride = {}): ModelOverrideRow {
	return {
		key: `mo${++modelOverrideKeySeq}`,
		pattern: entry.pattern ?? '',
		api_type: entry.api_type,
		chat_dialect: entry.chat_dialect,
		responses: responsesDraft(entry.responses),
		capabilities: entry.capabilities ?? {}
	}
}

export function emptyChannelRow(): ChannelRow {
	return {
		id: '',
		name: '',
		provider_type: 'chat_completion',
		base_url: '',
		api_key: '',
		weight: 1,
		enabled: true,
		models: [],
		passive_failure_count_threshold_override: null,
		passive_cooldown_seconds_override: null,
		passive_window_seconds_override: null,
		passive_rate_limit_cooldown_seconds_override: null,
		honor_rate_limit_override: null,
		active_probe_interval_seconds_override: null,
		active_probe_success_threshold_override: null,
		active_probe_model_override: '',
		active_probe_stream_override: null,
		affinity_enabled_override: null,
		affinity_idle_ttl_seconds_override: null,
		affinity_failback_mode_override: null,
		affinity_failback_delay_seconds_override: null,
		proxy_url: '',
		extra_headers: '',
		session_affinity_auto: null,
		websocket_supported: null,
		responses: null,
		chat_dialect: 'generic',
		model_overrides: []
	}
}

export function emptyForm(): ProviderForm {
	return {
		id: '',
		name: '',
		enabled: true,
		max_retries: -1,
		channel_max_retries: 0,
		channel_retry_interval_ms: 0,
		circuit_breaker_enabled: true,
		per_model_circuit_break: false,
		honor_rate_limit_override: null,
		active_probe_interval_seconds_override: null,
		active_probe_success_threshold_override: null,
		active_probe_model_override: '',
		active_probe_stream_override: null,
		request_timeout_ms_override: null,
		extra_fields_whitelist: [],
		strip_cross_protocol_nested_extra: null,
		allow_free_when_unpriced_override: null,
		allow_free_when_missing_usage_override: null,
		group_ids: [],
		priority: undefined,
		channels: [emptyChannelRow()],
		media_policy: {},
		downstream_wire: {},
		capability_overrides: [],
		transforms: []
	}
}

export function fromProvider(provider: Provider): ProviderForm {
	return {
		...emptyForm(),
		id: provider.id,
		name: provider.name,
		enabled: provider.enabled,
		max_retries: provider.max_retries,
		channel_max_retries: provider.channel_max_retries ?? 0,
		channel_retry_interval_ms: provider.channel_retry_interval_ms ?? 0,
		circuit_breaker_enabled: provider.circuit_breaker_enabled ?? true,
		per_model_circuit_break: provider.per_model_circuit_break ?? false,
		honor_rate_limit_override: provider.honor_rate_limit_override ?? null,
		active_probe_interval_seconds_override: provider.active_probe_interval_seconds_override ?? null,
		active_probe_success_threshold_override: provider.active_probe_success_threshold_override ?? null,
		active_probe_model_override: provider.active_probe_model_override ?? '',
		active_probe_stream_override: provider.active_probe_stream_override ?? null,
		request_timeout_ms_override: provider.request_timeout_ms_override ?? null,
		extra_fields_whitelist: provider.extra_fields_whitelist ?? [],
		strip_cross_protocol_nested_extra: provider.strip_cross_protocol_nested_extra ?? null,
		allow_free_when_unpriced_override: provider.allow_free_when_unpriced_override ?? null,
		allow_free_when_missing_usage_override: provider.allow_free_when_missing_usage_override ?? null,
		group_ids: [...(provider.group_ids ?? [])],
		priority: provider.priority,
		channels: provider.channels.map(channel => ({
			id: channel.id,
			name: channel.name,
			provider_type: channel.provider_type,
			base_url: channel.base_url,
			api_key: '',
			weight: channel.weight,
			enabled: channel.enabled,
			models: Object.entries(channel.models ?? {})
				.sort(([left], [right]) => left.localeCompare(right))
				.map(([model, entry]) => ({
					model,
					redirect: entry.redirect ?? ''
				})),
			passive_failure_count_threshold_override: channel.passive_failure_count_threshold_override ?? null,
			passive_cooldown_seconds_override: channel.passive_cooldown_seconds_override ?? null,
			passive_window_seconds_override: channel.passive_window_seconds_override ?? null,
			passive_rate_limit_cooldown_seconds_override: channel.passive_rate_limit_cooldown_seconds_override ?? null,
			honor_rate_limit_override: channel.honor_rate_limit_override ?? null,
			active_probe_interval_seconds_override: channel.active_probe_interval_seconds_override ?? null,
			active_probe_success_threshold_override: channel.active_probe_success_threshold_override ?? null,
			active_probe_model_override: channel.active_probe_model_override ?? '',
			active_probe_stream_override: channel.active_probe_stream_override ?? null,
			affinity_enabled_override: channel.affinity_enabled_override ?? null,
			affinity_idle_ttl_seconds_override: channel.affinity_idle_ttl_seconds_override ?? null,
			affinity_failback_mode_override: channel.affinity_failback_mode_override ?? null,
			affinity_failback_delay_seconds_override: channel.affinity_failback_delay_seconds_override ?? null,
			proxy_url: channel.proxy_url ?? '',
			extra_headers:
				channel.extra_headers && Object.keys(channel.extra_headers).length > 0
					? JSON.stringify(channel.extra_headers, null, 2)
					: '',
			session_affinity_auto: channel.session_affinity_auto ?? null,
			websocket_supported: channel.websocket_supported ?? null,
			responses: responsesDraft(channel.responses),
			chat_dialect: channel.chat_dialect ?? null,
			model_overrides: channel.model_overrides.map(modelOverrideRow)
		})),
		media_policy: provider.media_policy,
		downstream_wire: provider.downstream_wire,
		capability_overrides: provider.capability_overrides,
		transforms: (provider.transforms ?? []).map(rule => ({ ...rule, config: { ...rule.config } }))
	}
}

export function hasTrailingV1(baseUrl: string): boolean {
	return /\/v1\/?$/i.test(baseUrl.trim())
}

export function removeTrailingV1(baseUrl: string): string {
	return baseUrl.trim().replace(/\/v1\/?$/i, '')
}

/** PL2: "第 N 位 · 尝试全部 Channel / 最多 N 次" for a list position (0-based). */
export function providerRoutingSummary(position: number, maxRetries: number, t: TFunction): string {
	const retries =
		maxRetries < 0 ? t('providers.retryAllChannels') : t('providers.retryAtMost', { count: maxRetries + 1 })
	return `${t('providers.position', { position: position + 1 })} · ${retries}`
}

/** Mirror AHS-3 for the quick-test hint. */
export function resolveQuickTestModel(
	channel: MonoizeChannel,
	provider: Provider,
	globalProbeModel: string | null | undefined
): string | undefined {
	const configured = channel.active_probe_model_override ?? provider.active_probe_model_override ?? globalProbeModel
	if (configured != null && Object.hasOwn(channel.models, configured)) return configured

	return Object.keys(channel.models).sort()[0]
}

// MP-R3: a model counts as priced when its enabled `model_prices` row is
// complete for its billing mode.
export function buildPricedModelIdSet(modelPrices: ModelPriceRecord[]): Set<string> {
	return new Set(
		modelPrices
			.filter(record => {
				if (!record.enabled || record.catalog_quote_error) return false
				if (record.billing_mode === 'per_token') return record.input_usd_per_1m != null
				if (record.billing_mode === 'per_request') return record.per_request_usd != null
				return record.billing_expr != null
			})
			.map(record => record.model_id)
	)
}

export function normalizePricingModelId(model: string, reasoningSuffixMap: Record<string, string>): string {
	const trimmed = model.trim()
	if (!trimmed) return ''
	const suffixes = Array.from(
		new Set([...Object.keys(reasoningSuffixMap), ...BUILTIN_REASONING_SUFFIXES, OPENAI_COMPACT_PRICING_SUFFIX])
	).sort((a, b) => b.length - a.length || a.localeCompare(b))
	for (const suffix of suffixes) {
		if (trimmed.endsWith(suffix) && trimmed.length > suffix.length) {
			return trimmed.slice(0, -suffix.length)
		}
	}
	return trimmed
}

export function hasBillablePricingModelId(
	pricedModelIdSet: Set<string>,
	model: string,
	redirect: string | null | undefined,
	reasoningSuffixMap: Record<string, string>,
	aliases: Record<string, string> = {}
): boolean {
	const logical = normalizePricingModelId(model, reasoningSuffixMap)
	const upstream = redirect?.trim() || model
	const pricing = normalizePricingModelId(upstream, reasoningSuffixMap)
	for (const key of [model.trim(), logical, upstream.trim(), pricing]) {
		if (Object.hasOwn(aliases, key)) return pricedModelIdSet.has(aliases[key])
	}
	return pricedModelIdSet.has(pricing) || (pricing !== logical && pricedModelIdSet.has(logical))
}

export type HealthStatus = NonNullable<MonoizeChannel['_health_status']>
export type EffectiveChannelStatus = 'disabled' | 'no_traffic' | HealthStatus | 'unsaved'

/** PL18b: one status per Channel; disabled and zero weight hide health. */
export function effectiveChannelStatus(
	enabled: boolean,
	weight: number,
	health: HealthStatus
): Exclude<EffectiveChannelStatus, 'unsaved'>
export function effectiveChannelStatus(
	enabled: boolean,
	weight: number,
	health: HealthStatus | undefined
): EffectiveChannelStatus
export function effectiveChannelStatus(
	enabled: boolean,
	weight: number,
	health: HealthStatus | undefined
): EffectiveChannelStatus {
	if (health === undefined) return 'unsaved'
	if (!enabled) return 'disabled'
	if (weight === 0) return 'no_traffic'
	return health
}

function healthBadge(status: HealthStatus, t: TFunction) {
	if (status === 'healthy') {
		return (
			<StatusBadge variant='success'>
				<StatusDot variant='success' className='mr-1.5 h-1.5 w-1.5 motion-safe:animate-pulse' />
				{t('providers.statusHealthy')}
			</StatusBadge>
		)
	}
	return (
		<StatusBadge variant='destructive'>
			<StatusDot variant='destructive' className='mr-1.5 h-1.5 w-1.5 motion-safe:animate-pulse' />
			{t('providers.statusUnhealthy')}
		</StatusBadge>
	)
}

export function effectiveStatusBadge(status: EffectiveChannelStatus, t: TFunction) {
	if (status === 'disabled') return <Badge variant='secondary'>{t('providers.statusDisabled')}</Badge>
	if (status === 'no_traffic') return <Badge variant='secondary'>{t('providers.statusNoTraffic')}</Badge>
	if (status === 'unsaved') return <Badge variant='secondary'>{t('providers.editor.unsaved')}</Badge>
	return healthBadge(status, t)
}
