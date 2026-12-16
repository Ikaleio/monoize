import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronRight } from 'lucide-react'
import { OptionalSelectField, TriStateField } from '@/components/capabilities/capability-fields'
import { Button } from '@/components/ui/button'
import { FieldError } from '@/components/ui/field'
import { Label } from '@/components/ui/label'
import { ModifiedDot } from '@/components/ui/modified-dot'
import { Switch } from '@/components/ui/switch'
import type { ResponsesOptions } from '@/lib/api'
import { DEFAULT_RESPONSES, responseOptionKeys, responsesDraft, type ResponsesDraft } from './shared'

type Props = {
	overrideField?: string
	value: ResponsesDraft
	websocketSupported: boolean | null
	onChange: (value: ResponsesDraft) => void
	error: (field: string) => string | undefined
}

/** Edit the independent Responses options of a Channel or one model override. */
export function ResponsesOptionsEditor({ overrideField, value, websocketSupported, onChange, error }: Props) {
	const { t } = useTranslation()
	const [expanded, setExpanded] = useState(false)
	const field = overrideField ? `${overrideField}-responses` : 'responses'
	const options = value ?? DEFAULT_RESPONSES
	const update = (patch: ResponsesOptions) => onChange(responsesDraft(patch, options))
	const fieldError = (key: keyof ResponsesOptions) => error(`${field}-${key}`)
	const id = `channel-${field}`
	const prefixError = fieldError('auto_prefix')
	// Mount invalid controls even when closed so the dialog can reveal and focus them on save.
	const showFields = expanded || responseOptionKeys.some(fieldError)

	return <details className='group/responses min-w-0 rounded-lg border sm:col-span-2' onToggle={event => setExpanded(event.currentTarget.open)}>
		<summary className='flex cursor-pointer list-none items-center justify-between gap-3 rounded-lg p-3 text-sm focus-visible:ring-2 focus-visible:ring-ring'>
			<span className='flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1'>
				<span className='flex items-center gap-2 font-medium'>
					{t('providers.responses.title')}
					{value ? <><ModifiedDot /><span className='sr-only'>{t('providers.responses.customized')}</span></> : null}
				</span>
				<span className='text-muted-foreground'>{t(`providers.responses.${options.dialect}`)} · {t(`providers.responses.${options.transport}`)}</span>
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
			{value ? <Button type='button' size='sm' variant='outline' className='justify-self-start sm:col-span-2' onClick={() => onChange(null)}>{t('providers.responses.reset')}</Button> : null}
		</div> : null}
	</details>
}
