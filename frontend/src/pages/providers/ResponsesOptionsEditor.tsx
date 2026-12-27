import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronRight } from 'lucide-react'
import {
	CapabilityField,
	OptionalSelectField,
	TriStateField,
	type ValidityTracker
} from '@/components/capabilities/capability-controls'
import { Button } from '@/components/ui/button'
import { FieldError } from '@/components/ui/field'
import { Label } from '@/components/ui/label'
import { ModifiedDot } from '@/components/ui/modified-dot'
import { NumberField } from '@/components/ui/number-field'
import { Switch } from '@/components/ui/switch'
import type { ResponsesNamedStreams, ResponsesOptions } from '@/lib/responses-policy'
import {
	DEFAULT_RESPONSES,
	DEFAULT_STORE_TTL_SECONDS,
	MAX_STORE_TTL_SECONDS,
	MAX_STREAMS_PER_CONNECTION,
	MAX_WARM_CONNECTIONS,
	namedStreamsAllowed,
	namedStreamsLimit,
	responseOptionKeys,
	responsesDraft,
	type ResponsesDraft
} from './shared'

const NAMED_STREAM_POLICIES = ['preserve', 'reject'] as const
const CAPACITY_LABELS = {
	min_warm_connections: 'minWarmConnections',
	max_named_streams: 'maxNamedStreams',
	max_active_streams: 'maxActiveStreams'
} as const

type Props = {
	overrideField?: string
	value: ResponsesDraft
	websocketSupported: boolean | null
	onChange: (value: ResponsesDraft) => void
	error: (field: string) => string | undefined
	validity?: ValidityTracker
}

function WebSocketCapacityField({
	id,
	field,
	options,
	invalid,
	error,
	onChange,
	onValidityChange
}: {
	id: string
	field: keyof typeof CAPACITY_LABELS
	options: Required<ResponsesOptions>
	invalid: boolean
	error?: string
	onChange: (patch: ResponsesOptions) => void
	onValidityChange: (valid: boolean) => void
}) {
	const { t } = useTranslation()
	const label = CAPACITY_LABELS[field]
	const warm = field === 'min_warm_connections'
	const fallback = DEFAULT_RESPONSES[field]
	const blocked = options.dialect === 'codex' || options.transport === 'http'
	let hint = `${label}Hint`
	if (blocked) {
		hint = warm
			? `warmConnectionsUnsupported${options.dialect === 'codex' ? 'Codex' : 'Http'}`
			: 'invalidStreamLimitsUnsupported'
	}
	const errorId = `${id}-policy-error`
	return (
		<CapabilityField id={id} label={t(`providers.responses.${label}`)} hint={t(`providers.responses.${hint}`)}>
			<NumberField
				id={id}
				allowEmpty={warm}
				integer
				min={warm ? 0 : 1}
				max={warm ? MAX_WARM_CONNECTIONS : MAX_STREAMS_PER_CONNECTION}
				value={options[field]}
				placeholder={String(fallback)}
				disabled={blocked && options[field] === fallback && !invalid}
				aria-describedby={error ? errorId : `${id}-hint`}
				{...(error ? { 'aria-invalid': true as const } : {})}
				onValueChange={next => onChange({ [field]: next ?? fallback })}
				onValidityChange={onValidityChange}
			/>
			{error ? <FieldError id={errorId}>{error}</FieldError> : null}
		</CapabilityField>
	)
}

function NamedStreamsField({
	id,
	options,
	error,
	onChange
}: {
	id: string
	options: Required<ResponsesOptions>
	error?: string
	onChange: (named_streams: ResponsesNamedStreams) => void
}) {
	const { t } = useTranslation()
	const current = options.named_streams
	const limit = namedStreamsLimit(options)
	const policyHint = t(`providers.responses.namedStreamsHints.${current}`)
	const limitHint = limit ? t(`providers.responses.namedStreamsLimited${limit}`) : ''
	return (
		<OptionalSelectField
			id={id}
			label={t('providers.responses.namedStreams')}
			hint={limit === 'Http' ? limitHint : `${policyHint} ${limitHint}`.trim()}
			error={error}
			value={current === 'anonymize' ? undefined : current}
			// Keep an invalid stored policy listed so the select still shows it next to its error.
			options={NAMED_STREAM_POLICIES.filter(policy => policy === current || namedStreamsAllowed(policy, limit))}
			optionLabel={policy => t(`providers.responses.namedStreamsOptions.${policy}`)}
			unsetLabel={t('providers.responses.namedStreamsOptions.anonymize')}
			onChange={policy => onChange(policy ?? 'anonymize')}
		/>
	)
}

function StoreContinuationFields({
	id,
	options,
	fieldError,
	onChange,
	onValidityChange
}: {
	id: string
	options: Required<ResponsesOptions>
	fieldError: (key: keyof ResponsesOptions) => string | undefined
	onChange: (patch: ResponsesOptions) => void
	onValidityChange: (valid: boolean) => void
}) {
	const { t } = useTranslation()
	const switchId = `${id}-store_continuation`
	const ttlId = `${id}-store_ttl_seconds`
	const storeError = fieldError('store_continuation')
	const ttlError = fieldError('store_ttl_seconds')
	return (
		<>
			<div className='flex min-w-0 flex-col gap-2'>
				<div className='flex items-center justify-between gap-3'>
					<Label htmlFor={switchId}>{t('providers.responses.storeContinuation')}</Label>
					<Switch
						id={switchId}
						checked={options.store_continuation}
						// Retention applies only to stored continuation; the backend rejects it alone.
						onCheckedChange={store_continuation =>
							onChange(store_continuation ? { store_continuation } : { store_continuation, store_ttl_seconds: null })
						}
						aria-invalid={storeError ? true : undefined}
						aria-describedby={`${switchId}-${storeError ? 'error' : 'hint'}`}
					/>
				</div>
				{storeError ? <FieldError id={`${switchId}-error`}>{storeError}</FieldError> : null}
				<p id={`${switchId}-hint`} className='text-xs text-muted-foreground'>
					{t(options.dialect === 'codex' ? 'providers.responses.storeContinuationUnsupportedCodex' : 'providers.responses.storeContinuationHint')}
				</p>
			</div>
			<CapabilityField id={ttlId} label={t('providers.responses.storeTtlSeconds')} hint={t('providers.responses.storeTtlSecondsHint')}>
				<NumberField
					id={ttlId}
					allowEmpty
					integer
					min={1}
					max={MAX_STORE_TTL_SECONDS}
					value={options.store_ttl_seconds}
					placeholder={String(DEFAULT_STORE_TTL_SECONDS)}
					disabled={!options.store_continuation && options.store_ttl_seconds === null}
					aria-describedby={ttlError ? `${ttlId}-policy-error` : `${ttlId}-hint`}
					{...(ttlError ? { 'aria-invalid': true as const } : {})}
					onValueChange={store_ttl_seconds => onChange({ store_ttl_seconds })}
					onValidityChange={onValidityChange}
				/>
				{ttlError ? <FieldError id={`${ttlId}-policy-error`}>{ttlError}</FieldError> : null}
			</CapabilityField>
		</>
	)
}

function ProtocolSelectors({ id, options, update, fieldError }: {
	id: string
	options: Required<ResponsesOptions>
	update: (patch: ResponsesOptions) => void
	fieldError: (field: keyof ResponsesOptions) => string | undefined
}) {
	const { t } = useTranslation()
	return (
		<>
			<OptionalSelectField
				id={`${id}-dialect`}
				label={t('providers.responses.dialect')}
				hint={t('providers.responses.dialectHint')}
				error={fieldError('dialect')}
				value={options.dialect === 'standard' ? undefined : options.dialect}
				options={['codex'] as const}
				optionLabel={() => t('providers.responses.codex')}
				unsetLabel={t('providers.responses.standard')}
				onChange={dialect => update({ dialect: dialect ?? 'standard' })}
			/>
			<OptionalSelectField
				id={`${id}-transport`}
				label={t('providers.responses.transport')}
				hint={t(`providers.responses.${options.transport}Hint`)}
				error={fieldError('transport')}
				value={options.transport === 'follow' ? undefined : options.transport}
				options={['prefer_ws', 'http'] as const}
				optionLabel={transport => t(`providers.responses.${transport}`)}
				unsetLabel={t('providers.responses.follow')}
				onChange={transport => update({ transport: transport ?? 'follow' })}
			/>
			<OptionalSelectField
				id={`${id}-count_tokens_via`}
				label={t('providers.responses.countTokensVia')}
				hint={t('providers.responses.countTokensHint')}
				error={fieldError('count_tokens_via')}
				value={options.count_tokens_via ?? undefined}
				options={['messages', 'gemini'] as const}
				optionLabel={protocol => protocol === 'messages' ? 'Messages' : 'Gemini'}
				unsetLabel={t('providers.responses.countTokensNone')}
				onChange={protocol => update({ count_tokens_via: protocol ?? null })}
			/>
		</>
	)
}

/** Edit the independent Responses options of a Channel or one model override. */
export function ResponsesOptionsEditor({ overrideField, value, websocketSupported, onChange, error, validity }: Props) {
	const { t } = useTranslation()
	const [expanded, setExpanded] = useState(false)
	const [invalid, setInvalid] = useState<Record<string, boolean>>({})
	const field = overrideField ? `${overrideField}-responses` : 'responses'
	const options = value ?? DEFAULT_RESPONSES
	const update = (patch: ResponsesOptions) => onChange(responsesDraft(patch, options))
	const fieldError = (key: keyof ResponsesOptions) => error(`${field}-${key}`)
	const id = `channel-${field}`
	const prefixError = fieldError('auto_prefix')
	const track = (key: keyof ResponsesOptions) => (valid: boolean) => {
		setInvalid(previous => ({ ...previous, [key]: !valid }))
		validity?.(`${id}-${key}`)(valid)
	}
	const capacity = (key: keyof typeof CAPACITY_LABELS) => (
		<WebSocketCapacityField
			id={`${id}-${key}`}
			field={key}
			options={options}
			invalid={invalid[key]}
			error={fieldError(key)}
			onChange={update}
			onValidityChange={track(key)}
		/>
	)
	// Mount invalid controls even when closed so the dialog can reveal and focus them on save.
	const showFields = expanded || Object.values(invalid).some(Boolean) || responseOptionKeys.some(fieldError)

	return <details className='group/responses min-w-0 rounded-lg border sm:col-span-2' onToggle={event => setExpanded(event.currentTarget.open)}>
		<summary className='flex cursor-pointer list-none items-center justify-between gap-3 rounded-lg p-3 text-sm focus-visible:ring-2 focus-visible:ring-ring'>
			<span className='flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1'>
				<span className='flex items-center gap-2 font-medium'>
					{t('providers.responses.title')}
					{value ? <><ModifiedDot /><span className='sr-only'>{t('providers.responses.customized')}</span></> : null}
				</span>
				<span className='text-muted-foreground'>
					{t(`providers.responses.${options.dialect}`)} · {t(`providers.responses.${options.transport}`)}
					{options.min_warm_connections > 0 ? ` · ${t('providers.responses.minWarmConnectionsSummary', { count: options.min_warm_connections })}` : ''}
					{options.max_active_streams !== DEFAULT_RESPONSES.max_active_streams || options.max_named_streams !== DEFAULT_RESPONSES.max_named_streams
						? ` · ${options.max_active_streams}/${options.max_named_streams}`
						: ''}
					{options.named_streams !== 'anonymize' ? ` · ${t('providers.responses.namedStreamsSummary', { policy: t(`providers.responses.namedStreamsOptions.${options.named_streams}`) })}` : ''}
					{options.store_continuation ? ` · ${t('providers.responses.storeContinuationSummary')}` : ''}
				</span>
			</span>
			<ChevronRight className='size-4 shrink-0 transition-transform group-open/responses:rotate-90 motion-reduce:transition-none' aria-hidden='true' />
		</summary>
		{showFields ? <div className='grid grid-cols-1 gap-4 border-t p-3 text-sm sm:grid-cols-2'>
			{overrideField ? <p className='text-muted-foreground sm:col-span-2'>{t('providers.responses.overrideHint')}</p> : null}
			{websocketSupported === false && options.transport !== 'http' ? (
				<p className='text-warning-foreground sm:col-span-2'>{t('providers.responses.unsupported')}</p>
			) : null}
			<ProtocolSelectors id={id} options={options} update={update} fieldError={fieldError} />
			{(['continuation', 'multiplex', 'fork'] as const).map(key => (
				<TriStateField
					key={key}
					id={`${id}-${key}`}
					label={t(`providers.responses.${key}`)}
					hint={t(`providers.responses.${key}Hint`)}
					error={fieldError(key)}
					value={options[key] ?? undefined}
					unsetLabel={t(key === 'multiplex' ? 'providers.responses.autoOff' : 'providers.responses.auto')}
					onChange={next => update({ [key]: next ?? null })}
				/>
			))}
			<div className='flex min-w-0 flex-col gap-2'>
				<div className='flex items-center justify-between gap-3'>
					<Label htmlFor={`${id}-auto_prefix`}>{t('providers.responses.autoPrefix')}</Label>
					<Switch
						id={`${id}-auto_prefix`}
						checked={options.auto_prefix}
						onCheckedChange={auto_prefix => update({ auto_prefix })}
						aria-invalid={prefixError ? true : undefined}
						aria-describedby={`${id}-auto_prefix-${prefixError ? 'error' : 'hint'}`}
					/>
				</div>
				{prefixError ? <FieldError id={`${id}-auto_prefix-error`}>{prefixError}</FieldError> : null}
				<p id={`${id}-auto_prefix-hint`} className='text-xs text-muted-foreground'>{t('providers.responses.autoPrefixHint')}</p>
			</div>
			{capacity('min_warm_connections')}
			<NamedStreamsField
				id={`${id}-named_streams`}
				options={options}
				error={fieldError('named_streams')}
				onChange={named_streams => update({ named_streams })}
			/>
			{capacity('max_named_streams')}
			{capacity('max_active_streams')}
			<StoreContinuationFields
				id={id}
				options={options}
				fieldError={fieldError}
				onChange={update}
				onValidityChange={track('store_ttl_seconds')}
			/>
			{value ? <Button type='button' size='sm' variant='outline' className='justify-self-start sm:col-span-2' onClick={() => onChange(null)}>{t('providers.responses.reset')}</Button> : null}
		</div> : null}
	</details>
}
