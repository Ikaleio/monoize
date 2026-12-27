import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronDown, ChevronRight, ChevronUp, Plus, Trash2 } from 'lucide-react'
import {
	CapabilityField,
	OptionalSelectField,
	type ValidityTracker
} from '@/components/capabilities/capability-controls'
import { CapabilityPatchFields } from '@/components/capabilities/capability-fields'
import { Button } from '@/components/ui/button'
import { FieldError } from '@/components/ui/field'
import { Input } from '@/components/ui/input'
import {
	Select,
	SelectContent,
	SelectGroup,
	SelectItem,
	SelectTrigger,
	SelectValue
} from '@/components/ui/select'
import type { ChatDialect, ProviderType } from '@/lib/api'
import { BUDGET_TIERS, patchFieldCount } from '@/lib/capabilities'
import { ResponsesOptionsEditor } from './ResponsesOptionsEditor'
import { CHAT_DIALECTS, modelOverrideRow, PROVIDER_TYPE_CONFIG, type ModelOverrideRow } from './shared'

const providerTypes = Object.keys(PROVIDER_TYPE_CONFIG) as ProviderType[]

/**
 * Whether a model that override `index` matches can run as Chat Completions. The last matching
 * override that sets an API type decides it, so only a later override can replace a type the
 * override sets itself, while any other override can replace the Channel's type.
 */
function mayUseChatCompletions(rows: ModelOverrideRow[], index: number, channelType: ProviderType): boolean {
	const ownType = rows[index].pattern.trim() ? rows[index].api_type : undefined
	if ((ownType ?? channelType) === 'chat_completion') return true
	return rows.some((row, other) =>
		(ownType ? other > index : other !== index) && row.pattern.trim() !== '' && row.api_type === 'chat_completion')
}

type EditorProps = {
	rows: ModelOverrideRow[]
	/** The Channel's own API type, which applies when no matching override sets one. */
	channelType: ProviderType
	websocketSupported: boolean | null
	onChange: (rows: ModelOverrideRow[]) => void
	/**
	 * PL26 validation message of a Channel field. Override fields are
	 * `model_overrides-<row key>-<control>`; their focus target is `channel-<field>`.
	 */
	error: (field: string) => string | undefined
	validity: ValidityTracker
}

/** The ordered `model_overrides` list of one Channel. */
export function ChannelModelOverridesEditor({ rows, channelType, websocketSupported, onChange, error, validity }: EditorProps) {
	const { t } = useTranslation()
	const move = (from: number, to: number) => {
		const next = [...rows]
		next.splice(to, 0, ...next.splice(from, 1))
		onChange(next)
	}
	return <div className='flex flex-col gap-3 sm:col-span-2'>
		<p className='text-xs leading-relaxed text-muted-foreground'>{t('providers.editor.modelOverridesHint')}</p>
		{rows.length > 0 ? (
			<ol className='flex flex-col gap-3'>
				{rows.map((row, index) => (
					<ModelOverrideItem
						key={row.key}
						row={row}
						position={index + 1}
						isFirst={index === 0}
						isLast={index === rows.length - 1}
						channelType={channelType}
						websocketSupported={websocketSupported}
						showChatPaths={mayUseChatCompletions(rows, index, channelType)}
						onChange={next => onChange(rows.map(item => item.key === row.key ? next : item))}
						onMove={offset => move(index, index + offset)}
						onRemove={() => onChange(rows.filter(item => item.key !== row.key))}
						error={error}
						validity={validity}
					/>
				))}
			</ol>
		) : null}
		<Button
			type='button'
			variant='outline'
			className='self-start'
			onClick={() => {
				const row = modelOverrideRow()
				onChange([...rows, row])
				requestAnimationFrame(() => document.getElementById(`channel-model_overrides-${row.key}-pattern`)?.focus())
			}}
		>
			<Plus data-icon />
			{t('providers.editor.addOverride')}
		</Button>
	</div>
}

function ModelOverrideItem({ row, position, isFirst, isLast, channelType, websocketSupported, showChatPaths, onChange, onMove, onRemove, error, validity }: {
	row: ModelOverrideRow
	position: number
	isFirst: boolean
	isLast: boolean
	channelType: ProviderType
	websocketSupported: boolean | null
	showChatPaths: boolean
	onChange: (row: ModelOverrideRow) => void
	onMove: (offset: -1 | 1) => void
	onRemove: () => void
	error: (field: string) => string | undefined
	validity: ValidityTracker
}) {
	const { t } = useTranslation()
	// Captured at mount: clearing the last field of an open section must not collapse it.
	const [initialCapabilities] = useState(row.capabilities)
	const field = `model_overrides-${row.key}`
	const id = `channel-${field}`
	const patternError = error(`${field}-pattern`)
	const rowError = patternError ?? error(`${field}-api_type`)
	const tierError = BUDGET_TIERS.map(tier => error(`${field}-capabilities-effort-${tier}`)).find(Boolean)
	const capabilitiesError = error(`${field}-capabilities`)
	const hasPattern = row.pattern.trim() !== ''
	const capabilityCount = patchFieldCount(row.capabilities)
	const iconButton = 'size-11 touch-manipulation sm:size-8'

	return <li className='flex flex-col gap-4 rounded-lg border p-2 sm:p-4'>
		<div className='flex items-center justify-between gap-2'>
			<h5 className='text-sm font-medium'>{t('providers.editor.modelOverrideLabel', { index: position })}</h5>
			<div className='flex items-center gap-1'>
				<Button type='button' size='icon' variant='ghost' className={iconButton} disabled={isFirst} onClick={() => onMove(-1)} aria-label={t('providers.editor.moveOverrideUp', { index: position })}><ChevronUp aria-hidden='true' /></Button>
				<Button type='button' size='icon' variant='ghost' className={iconButton} disabled={isLast} onClick={() => onMove(1)} aria-label={t('providers.editor.moveOverrideDown', { index: position })}><ChevronDown aria-hidden='true' /></Button>
				<Button type='button' size='icon' variant='ghost' className={iconButton} onClick={onRemove} aria-label={t('providers.editor.deleteOverride', { index: position })}><Trash2 className='text-error-foreground' aria-hidden='true' /></Button>
			</div>
		</div>
		<div className='grid grid-cols-1 gap-4 sm:grid-cols-2'>
			<CapabilityField id={`${id}-pattern`} label={t('providers.editor.overridePattern')}>
				<Input
					id={`${id}-pattern`}
					value={row.pattern}
					placeholder={t('providers.editor.modelOverrideAllModels')}
					className='font-mono'
					autoComplete='off'
					spellCheck={false}
					aria-invalid={patternError ? true : undefined}
					aria-describedby={rowError ? `${id}-error` : undefined}
					onChange={event => onChange({ ...row, pattern: event.target.value })}
				/>
			</CapabilityField>
			{hasPattern ? (
				<OptionalSelectField
					id={`${id}-api_type`}
					label={t('providers.editor.apiType')}
					value={row.api_type}
					options={providerTypes}
					optionLabel={type => PROVIDER_TYPE_CONFIG[type].label}
					unsetLabel={t('providers.editor.modelOverrideApiTypeDefault', { type: PROVIDER_TYPE_CONFIG[channelType].label })}
					onChange={api_type => onChange({
						...row,
						api_type,
						chat_dialect: api_type === 'chat_completion' ? row.chat_dialect ?? 'generic' : undefined,
						responses: api_type === 'responses' ? row.responses : null
					})}
				/>
			) : (
				<p className='text-xs text-muted-foreground sm:self-end sm:pb-3'>{t('providers.editor.modelOverrideApiTypeNeedsPattern')}</p>
			)}
			{hasPattern && row.api_type === 'chat_completion' ? (
				<CapabilityField id={`${id}-chat_dialect`} label={t('providers.chatDialect')}>
					<Select value={row.chat_dialect ?? 'generic'} onValueChange={(chat_dialect: ChatDialect) => onChange({ ...row, chat_dialect })}>
						<SelectTrigger id={`${id}-chat_dialect`}><SelectValue /></SelectTrigger>
						<SelectContent><SelectGroup>{CHAT_DIALECTS.map(dialect => <SelectItem key={dialect} value={dialect}>{t(`providers.chatDialects.${dialect}`)}</SelectItem>)}</SelectGroup></SelectContent>
					</Select>
				</CapabilityField>
			) : null}
		</div>
		{rowError ? <FieldError id={`${id}-error`}>{rowError}</FieldError> : null}
		{hasPattern && row.api_type === 'responses' ? (
			<ResponsesOptionsEditor
				overrideField={field}
				value={row.responses}
				websocketSupported={websocketSupported}
				onChange={responses => onChange({ ...row, responses })}
				error={error}
				validity={validity}
			/>
		) : null}
		<details className='group/override rounded-lg border' open={patchFieldCount(initialCapabilities) > 0 || undefined}>
			<summary className='flex cursor-pointer list-none items-center justify-between gap-3 p-3'>
				<span className='min-w-0 text-sm font-medium'>{t('capabilities.rules.patchTitle')}</span>
				<span className='flex shrink-0 items-center gap-2 whitespace-nowrap text-sm text-muted-foreground'>
					{capabilityCount > 0 ? t('capabilities.editor.setCount', { count: capabilityCount }) : t('capabilities.editor.noneSet')}
					<ChevronRight className='size-4 transition-transform group-open/override:rotate-90' aria-hidden='true' />
				</span>
			</summary>
			<div className='flex flex-col gap-3 border-t p-2 sm:p-3'>
				<p className='text-xs text-muted-foreground'>{t('providers.editor.modelOverrideCapabilitiesHint')}</p>
				{capabilitiesError ? <FieldError>{capabilitiesError}</FieldError> : null}
				<CapabilityPatchFields
					idPrefix={`${id}-capabilities`}
					value={row.capabilities}
					initialValue={initialCapabilities}
					showChatPaths={showChatPaths}
					onChange={capabilities => onChange({ ...row, capabilities })}
					validity={validity}
					effortBudgetsError={tierError}
				/>
			</div>
		</details>
	</li>
}
