import { useId, useState } from 'react'
import { CalendarIcon } from 'lucide-react'
import {
	format,
	addDays,
	startOfDay,
	startOfMonth,
	subDays,
	subMonths,
	type Locale
} from 'date-fns'
import { enUS, ja, zhCN, zhTW } from 'date-fns/locale'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Calendar } from '@/components/ui/calendar'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { cn } from '@/lib/utils'
import { formatLogWindow, parseLogTime, RELATIVE_TIME_RANGES, type RelativeTimeRange, type TimeRangeValue } from './time-range'

type FixedPreset = 'today' | 'yesterday' | 'this_month' | 'last_month'
type TimeRangePreset = RelativeTimeRange | FixedPreset

interface DateRangePickerProps {
	value: TimeRangeValue
	onChange: (next: TimeRangeValue) => void
	language: string
	t: (key: string) => string
}

const PRESET_LABEL_KEYS: Record<TimeRangePreset, string> = {
	'1h': 'requestLogs.timeRange1h',
	'24h': 'requestLogs.timeRange24h',
	'7d': 'requestLogs.timeRange7d',
	'30d': 'requestLogs.timeRange30d',
	today: 'requestLogs.timeRangeToday',
	yesterday: 'requestLogs.timeRangeYesterday',
	this_month: 'requestLogs.timeRangeThisMonth',
	last_month: 'requestLogs.timeRangeLastMonth'
}

const FIXED_PRESETS: FixedPreset[] = ['today', 'yesterday', 'this_month', 'last_month']

function calendarLocale(language: string): Locale {
	if (language === 'zh-TW') return zhTW
	if (language.startsWith('zh')) return zhCN
	if (language.startsWith('ja')) return ja
	return enUS
}

function applyFixedPreset(preset: FixedPreset): { from: Date; to?: Date } {
	const now = new Date()
	switch (preset) {
		case 'today':
			return { from: startOfDay(now) }
		case 'yesterday':
			return { from: startOfDay(subDays(now, 1)), to: startOfDay(now) }
		case 'this_month':
			return { from: startOfMonth(now) }
		case 'last_month':
			return { from: startOfMonth(subMonths(now, 1)), to: startOfMonth(now) }
	}
}

function parseDatetimeInput(input: string, upper = false): Date | null | undefined {
	const text = input.trim()
	if (!text) return undefined
	const stamp = parseLogTime(text)
	if (!stamp || stamp.length !== text.length) return null
	return new Date(stamp.value.getTime() + (upper ? stamp.unit : 0))
}

function detectFixedPreset(from: Date | undefined, to: Date | undefined): FixedPreset | null {
	if (!from) return null
	const close = (a: Date, b: Date) => Math.abs(a.getTime() - b.getTime()) < 1000
	const now = new Date()
	if (!to && close(from, startOfDay(now))) return 'today'
	if (!to && close(from, startOfMonth(now))) return 'this_month'
	if (to && close(from, startOfDay(subDays(now, 1))) && close(to, startOfDay(now))) {
		return 'yesterday'
	}
	if (to && close(from, startOfMonth(subMonths(now, 1))) && close(to, startOfMonth(now))) {
		return 'last_month'
	}
	return null
}

const formatInput = (date: Date | undefined) => (date ? format(date, 'yyyy-MM-dd HH:mm:ss') : '')

function formatCustomRangeLabel(from: Date | undefined, to: Date | undefined): string | null {
	const windowLabel = formatLogWindow(from, to)
	if (windowLabel) return windowLabel
	if (!from && !to) return null
	return `${formatInput(from)} – ${formatInput(to && new Date(to.getTime() - 1))}`
}

function PresetBar({
	active,
	onClear,
	onRelative,
	onFixed,
	t
}: {
	active: TimeRangePreset | 'all' | null
	onClear: () => void
	onRelative: (preset: RelativeTimeRange) => void
	onFixed: (preset: FixedPreset) => void
	t: DateRangePickerProps['t']
}) {
	const button = (value: TimeRangePreset | 'all', label: string, onClick: () => void) => (
		<Button
			key={value}
			variant='ghost'
			size='sm'
			aria-pressed={active === value}
			className={cn('shrink-0 text-sm h-9 px-2', active === value && 'bg-primary/10 ring-1 ring-inset ring-primary')}
			onClick={onClick}
		>
			{t(label)}
		</Button>
	)
	return (
		<div className='[contain:inline-size] overflow-x-auto border-b scrollbar-gutter-stable'>
			<div className='flex gap-1 p-2 w-max min-w-full'>
				{button('all', 'requestLogs.timeRangeAll', onClear)}
				{RELATIVE_TIME_RANGES.map(preset => button(preset, PRESET_LABEL_KEYS[preset], () => onRelative(preset)))}
				{FIXED_PRESETS.map(preset => button(preset, PRESET_LABEL_KEYS[preset], () => onFixed(preset)))}
			</div>
		</div>
	)
}

export function DateRangePicker({ value, onChange, language, t }: DateRangePickerProps) {
	const { range, from, to } = value
	const [open, setOpen] = useState(false)
	const [fromText, setFromText] = useState('')
	const [toText, setToText] = useState('')
	const [inputError, setInputError] = useState<'from' | 'to' | 'order' | null>(null)
	const fromId = useId()
	const toId = useId()
	const errorId = useId()

	const activePreset: TimeRangePreset | null = range ?? detectFixedPreset(from, to)
	const isAllTime = !range && !from && !to

	const syncDrafts = (nextFrom: Date | undefined, nextTo: Date | undefined) => {
		setFromText(formatInput(nextFrom))
		setToText(formatInput(nextTo && new Date(nextTo.getTime() - 1)))
		setInputError(null)
	}

	const handleOpenChange = (next: boolean) => {
		if (next) syncDrafts(from, to)
		setOpen(next)
	}

	const handleRelative = (preset: RelativeTimeRange) => {
		onChange({ range: preset })
		setOpen(false)
	}

	const handleFixed = (preset: FixedPreset) => {
		onChange(applyFixedPreset(preset))
		setOpen(false)
	}

	const handleCalendarSelect = (selected: { from?: Date; to?: Date } | undefined) => {
		if (!selected?.from) {
			syncDrafts(undefined, undefined)
			onChange({})
			return
		}
		const adjustedTo = selected.to ? startOfDay(addDays(selected.to, 1)) : undefined
		syncDrafts(selected.from, adjustedTo)
		onChange({ from: selected.from, to: adjustedTo })
	}

	const handleClear = () => {
		onChange({})
		setOpen(false)
	}

	// LOGS-4: manual input commits only on Enter or Apply. Invalid text keeps
	// the previous filter and shows an inline error instead of resetting it.
	const commitDateInputs = () => {
		const nextFrom = parseDatetimeInput(fromText)
		const nextTo = parseDatetimeInput(toText, true)
		if (nextFrom === null) {
			setInputError('from')
			return
		}
		if (nextTo === null) {
			setInputError('to')
			return
		}
		if (nextFrom && nextTo && nextFrom >= nextTo) {
			setInputError('order')
			return
		}
		setInputError(null)
		onChange({ from: nextFrom, to: nextTo })
	}

	const label =
		activePreset ? t(PRESET_LABEL_KEYS[activePreset])
		: (formatCustomRangeLabel(from, to) ?? t('requestLogs.timeRangeAll'))

	const errorMessage =
		inputError === 'order' ? t('requestLogs.timeRangeOrderError')
		: inputError ? t('requestLogs.timeRangeFormatError')
		: null

	return (
		<Popover open={open} onOpenChange={handleOpenChange}>
			<PopoverTrigger asChild>
				<Button
					variant='outline'
					className={cn(
						'h-9 max-w-full justify-start text-left font-normal gap-2 min-w-[140px]',
						isAllTime && 'text-muted-foreground'
					)}
				>
					<CalendarIcon aria-hidden='true' />
					<span className='truncate text-sm'>{label}</span>
				</Button>
			</PopoverTrigger>
			<PopoverContent className='w-auto p-0 max-sm:w-[22rem]' align='start' side='bottom'>
				<div>
					<PresetBar
						active={isAllTime ? 'all' : activePreset}
						onClear={handleClear}
						onRelative={handleRelative}
						onFixed={handleFixed}
						t={t}
					/>
					<div className='p-2 space-y-2'>
						<form
							className='flex flex-col gap-1.5 px-1'
							onSubmit={e => {
								e.preventDefault()
								commitDateInputs()
							}}
						>
							<label htmlFor={fromId} className='sr-only'>
								{t('requestLogs.timeRangeFrom')}
							</label>
							<Input
								id={fromId}
								className='h-9 text-sm font-mono w-full'
								placeholder={t('requestLogs.timeRangeFrom')}
								value={fromText}
								aria-invalid={inputError === 'from' || inputError === 'order'}
								aria-describedby={errorMessage ? errorId : undefined}
								onChange={e => {
									setFromText(e.target.value)
									setInputError(null)
								}}
							/>
							<label htmlFor={toId} className='sr-only'>
								{t('requestLogs.timeRangeTo')}
							</label>
							<Input
								id={toId}
								className='h-9 text-sm font-mono w-full'
								placeholder={t('requestLogs.timeRangeTo')}
								value={toText}
								aria-invalid={inputError === 'to' || inputError === 'order'}
								aria-describedby={errorMessage ? errorId : undefined}
								onChange={e => {
									setToText(e.target.value)
									setInputError(null)
								}}
							/>
							{errorMessage && (
								<p id={errorId} role='alert' className='text-sm text-error-foreground'>
									{errorMessage}
								</p>
							)}
							<Button type='submit' size='sm' variant='secondary' className='h-9 self-end text-sm'>
								{t('requestLogs.timeRangeApply')}
							</Button>
						</form>
						<Calendar
							className='max-sm:w-full max-sm:p-1'
							mode='range'
							selected={from ? { from, to: to && new Date(to.getTime() - 1) } : undefined}
							onSelect={handleCalendarSelect}
							numberOfMonths={1}
							disabled={{ after: new Date() }}
							locale={calendarLocale(language)}
						/>
					</div>
				</div>
			</PopoverContent>
		</Popover>
	)
}
