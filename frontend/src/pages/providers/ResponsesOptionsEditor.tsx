import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronRight } from 'lucide-react'
import {
	CapabilityField,
	OptionalSelectField,
	TriStateField,
	type ValidityTracker
} from '@/components/capabilities/capability-fields'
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
	MAX_WARM_CONNECTIONS,
	namedStreamsAllowed,
	namedStreamsLimit,
	responseOptionKeys,
	responsesDraft,
	type ResponsesDraft
} from './shared'

const NAMED_STREAM_POLICIES = ['preserve', 'reject'] as const

type Props = {
	overrideField?: string
	value: ResponsesDraft
	websocketSupported: boolean | null
	onChange: (value: ResponsesDraft) => void
	error: (field: string) => string | undefined
	validity?: ValidityTracker
}

function WarmConnectionsField({
	id,
	options,
	error,
	onChange,
	onValidityChange
}: {
	id: string
	options: Required<ResponsesOptions>
	error?: string
	onChange: (min_warm_connections: number) => void
	onValidityChange: (valid: boolean) => void
}) {
	const { t } = useTranslation()
	const [numberValid, setNumberValid] = useState(true)
	const blockedByCodex = options.dialect === 'codex'
	const blockedByHttp = !blockedByCodex && options.transport === 'http'
	const blocked = blockedByCodex || blockedByHttp
	const hint = blockedByCodex
		? t('providers.responses.warmConnectionsUnsupportedCodex')
		: blockedByHttp
			? t('providers.responses.warmConnectionsUnsupportedHttp')
			: t('providers.responses.minWarmConnectionsHint')
	const errorId = `${id}-policy-error`
	return (
		<CapabilityField id={id} label={t('providers.responses.minWarmConnections')} hint={hint}>
			<NumberField
				id={id}
				allowEmpty
				integer
				min={0}
				max={MAX_WARM_CONNECTIONS}
				value={options.min_warm_connections}
				placeholder='0'
				disabled={blocked && options.min_warm_connections === 0 && numberValid}
				aria-describedby={error ? errorId : `${id}-hint`}
				{...(error ? { 'aria-invalid': true as const } : {})}
				onValueChange={next => onChange(next ?? 0)}
				onValidityChange={valid => {
					setNumberValid(valid)
					onValidityChange(valid)
				}}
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

/** Edit the independent Responses options of a Channel or one model override. */
export function ResponsesOptionsEditor({ overrideField, value, websocketSupported, onChange, error, validity }: Props) {
	const { t } = useTranslation()
	const [expanded, setExpanded] = useState(false)
	const [warmValid, setWarmValid] = useState(true)
	const [ttlValid, setTtlValid] = useState(true)
	const field = overrideField ? `${overrideField}-responses` : 'responses'
	const options = value ?? DEFAULT_RESPONSES
	const update = (patch: ResponsesOptions) => onChange(responsesDraft(patch, options))
	const fieldError = (key: keyof ResponsesOptions) => error(`${field}-${key}`)
	const id = `channel-${field}`
	const prefixError = fieldError('auto_prefix')
	const warmId = `${id}-min_warm_connections`
	const ttlId = `${id}-store_ttl_seconds`
	// Mount invalid controls even when closed so the dialog can reveal and focus them on save.
	const showFields = expanded || !warmValid || !ttlValid || responseOptionKeys.some(fieldError)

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
					{options.named_streams !== 'anonymize' ? ` · ${t('providers.responses.namedStreamsSummary', { policy: t(`providers.responses.namedStreamsOptions.${options.named_streams}`) })}` : ''}
					{options.store_continuation ? ` · ${t('providers.responses.storeContinuationSummary')}` : ''}
				</span>
			</span>
			<ChevronRight className='size-4 shrink-0 transition-transform group-open/responses:rotate-90 motion-reduce:transition-none' aria-hidden='true' />
		</summary>
		{showFields ? <div className='grid gap-4 border-t p-3 text-sm sm:grid-cols-2'>
			{overrideField ? <p className='text-muted-foreground sm:col-span-2'>{t('providers.responses.overrideHint')}</p> : null}
			{websocketSupported === false && options.transport !== 'http' ? (
				<p className='text-warning-foreground sm:col-span-2'>{t('providers.responses.unsupported')}</p>
			) : null}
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
			{(['continuation', 'multiplex', 'fork'] as const).map(key => (
				<TriStateField
					key={key}
					id={`${id}-${key}`}
					label={t(`providers.responses.${key}`)}
					hint={t(`providers.responses.${key}Hint`)}
					error={fieldError(key)}
					value={options[key] ?? undefined}
					unsetLabel={t(key === 'continuation' ? 'providers.responses.auto' : 'providers.responses.autoOff')}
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
			<WarmConnectionsField
				id={warmId}
				options={options}
				error={fieldError('min_warm_connections')}
				onChange={min_warm_connections => update({ min_warm_connections })}
				onValidityChange={valid => {
					setWarmValid(valid)
					validity?.(warmId)(valid)
				}}
			/>
			<NamedStreamsField
				id={`${id}-named_streams`}
				options={options}
				error={fieldError('named_streams')}
				onChange={named_streams => update({ named_streams })}
			/>
			<StoreContinuationFields
				id={id}
				options={options}
				fieldError={fieldError}
				onChange={update}
				onValidityChange={valid => {
					setTtlValid(valid)
					validity?.(ttlId)(valid)
				}}
			/>
			{value ? <Button type='button' size='sm' variant='outline' className='justify-self-start sm:col-span-2' onClick={() => onChange(null)}>{t('providers.responses.reset')}</Button> : null}
		</div> : null}
	</details>
}
