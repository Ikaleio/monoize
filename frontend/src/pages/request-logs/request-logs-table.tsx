import { memo, useCallback, useLayoutEffect, useRef, useState, type ComponentProps, type ReactNode, type UIEvent } from 'react'
import { ChevronDown } from 'lucide-react'
import * as features from '@/features'
import { cn } from '@/lib/utils'
import { ModelBadge } from '@/components/ModelBadge'
import { formatDateTime } from '@/lib/format-time'
import { formatCost, logStatus } from './utils'
import { TableVirtuoso, Virtuoso } from 'react-virtuoso'
import { Skeleton } from '@/components/ui/skeleton'
import { EmptyState } from '@/components/ui/empty-state'
import { QueryError } from '@/components/ui/query-error'
import type { RequestLog } from '@/lib/request-log-types'
import { LogTooltipProvider } from './cell-tooltip'
import { LogRowCells } from './log-row-cells'
import { RequestedModel } from './model-names'

interface RequestLogsTableProps {
	filterKey: string
	compact: boolean
	showUsage: boolean
	affinityTargetNames: ReadonlyMap<string, string>
	emptyTitle: string
	/** Set when the list request failed; rendered instead of the empty state. */
	error: unknown
	isAdmin: boolean
	isInitialLoading: boolean
	logs: RequestLog[]
	onAtTopChange: (atTop: boolean) => void
	onLoadMore: () => void
	onSearchId: (field: 'request_id' | 'session_id', id: string) => void
	onRetry: () => unknown
	onTooltipOpenChange: (tooltipId: string, open: boolean) => void
	retrying: boolean
	showIp: boolean
	t: (key: string, options?: Record<string, unknown>) => string
}

const tableComponents = {
	Table: (props: ComponentProps<'table'>) => (
		<table
			{...props}
			className='w-full table-auto text-xs'
			style={{ minWidth: features.apiKeys && features.prices ? '60rem' : '52rem' }}
		/>
	),
	TableHead: (props: ComponentProps<'thead'>) => (
		<thead {...props} className='[&_tr]:border-b' />
	),
	TableBody: (props: ComponentProps<'tbody'>) => (
		<tbody {...props} className='[&_tr:last-child]:border-0' />
	),
	TableRow: (props: ComponentProps<'tr'>) => (
		<tr
			{...props}
			className='h-11 border-b align-middle transition-colors hover:bg-muted/50'
		/>
	)
}

function RequestLogsTableHeader({ isAdmin, t }: Pick<RequestLogsTableProps, 'isAdmin' | 't'>) {
	return (
		<tr className='border-b bg-muted/30'>
			<th className='w-[11rem] whitespace-nowrap py-1.5 pl-2 pr-2 text-left font-medium text-muted-foreground'>
				{t('requestLogs.time')} / {t('requestLogs.requestId')}
			</th>
			<th className='min-w-[13.5rem] text-left font-medium text-muted-foreground px-2 py-1.5 whitespace-nowrap'>
				{t('requestLogs.model')}
				{isAdmin ? ` / ${t('requestLogs.channel')}` : null}
			</th>
			{features.apiKeys && (
				<th className='min-w-24 whitespace-nowrap px-2 py-1.5 text-left font-medium text-muted-foreground'>
					{features.accounts && isAdmin ? `${t('requestLogs.username')} / ` : null}
					{t('requestLogs.tokenName')}
				</th>
			)}
			<th className='w-[10rem] text-left font-medium text-muted-foreground px-1 py-1.5 whitespace-nowrap'>
				{t('requestLogs.duration')}
			</th>
			<th className='min-w-32 whitespace-nowrap px-2 py-1.5 text-right font-medium text-muted-foreground'>
				{t('requestLogs.input')}
			</th>
			<th className='min-w-24 whitespace-nowrap px-2 py-1.5 text-right font-medium text-muted-foreground'>
				{t('requestLogs.output')}
			</th>
			{features.prices && (
				<th className='min-w-[8.5rem] text-right font-medium text-muted-foreground px-2 py-1.5 whitespace-nowrap'>
					{t('requestLogs.cost')}
				</th>
			)}
			{features.clientIps && (
				<th className='text-left font-medium text-muted-foreground pl-2 pr-2 py-1.5 whitespace-nowrap'>
					{t('requestLogs.requestIp')}
				</th>
			)}
		</tr>
	)
}

const usageGrid = 'grid grid-cols-[1.08fr_1fr_1.65fr_1.27fr] max-[360px]:grid-cols-[1.25fr_1fr_1.38fr_1.1fr] gap-x-1.5 px-2.5 [&>*]:min-w-0'

const DesktopLog = memo(LogRowCells)

const CompactLog = memo(function CompactLog({ log, t, showUsage, ...props }: ComponentProps<typeof LogRowCells> & { showUsage: boolean }) {
	const [expanded, setExpanded] = useState(false)
	const status = logStatus(log.status, t)
	const header = (channel?: ReactNode) => (
		<div className='relative min-w-0 text-left'>
			<div className='flex flex-wrap items-center gap-x-2'>
				<RequestedModel log={log} />
				<ModelBadge
					model={log.model}
					showDetails={false}
					truncateModelText={false}
					className='h-auto min-h-6 whitespace-normal border-0 px-0 py-0.5 text-[13px] [overflow-wrap:anywhere] hover:bg-transparent'
				/>
				{channel}
			</div>
			<button
				type='button'
				className='flex w-full flex-wrap items-center gap-x-1.5 text-xs max-[359px]:gap-x-1 tabular-nums after:absolute after:inset-x-0 after:-inset-y-1 focus-visible:outline-none focus-visible:after:ring-2 focus-visible:after:ring-ring'
				aria-expanded={expanded}
				onClick={() => setExpanded(prev => !prev)}
			>
				<span className='sr-only'>{log.model}</span>
				<time className='text-muted-foreground' dateTime={log.created_at}>{formatDateTime(log.created_at)}</time>
				<span className='flex items-center gap-1'>
					<span className={`size-1.5 rounded-full ${status.color}`} />
					{status.label}
				</span>
				<span className='ml-auto flex items-center gap-1 text-sm font-medium max-[359px]:text-[13px]'>
					{features.prices && formatCost(log.billing?.charge_nano_usd)}
					<ChevronDown className={expanded ? 'size-4 rotate-180' : 'size-4'} aria-hidden />
				</span>
			</button>
		</div>
	)
	return (
		<table className='w-full table-fixed border-b text-sm hover:bg-muted/30'>
			<tbody>
				<tr className={cn(
					usageGrid,
					'items-center py-1 [&>td:not([data-usage],[data-pair])]:col-span-full [&>td:not([data-usage])]:text-left [&>td[data-pair]]:col-span-2',
					expanded && 'gap-y-1',
				)}>
					<LogRowCells {...props} t={t} log={log} compact={{ header, expanded, showUsage }} />
				</tr>
			</tbody>
		</table>
	)
})

export function RequestLogsTable({
	filterKey,
	compact,
	showUsage,
	affinityTargetNames,
	emptyTitle,
	error,
	isAdmin,
	isInitialLoading,
	logs,
	onAtTopChange,
	onLoadMore,
	onSearchId,
	onRetry,
	onTooltipOpenChange,
	retrying,
	showIp,
	t
}: RequestLogsTableProps) {
	const scroller = useRef<HTMLElement | null>(null)
	const bindScroller = useCallback((node: HTMLElement | Window | null) => {
		scroller.current = node instanceof HTMLElement ? node : null
	}, [])
	// Remounting Virtuoso would briefly hide the local matches when the URL updates.
	useLayoutEffect(() => {
		scroller.current?.scrollTo({ top: 0 })
	}, [filterKey])

	if (isInitialLoading) {
		return (
			<div className='h-full min-h-[20rem] space-y-1.5 p-4'>
				{Array.from({ length: 24 }).map((_, i) => (
					<Skeleton key={i} className='h-9 w-full' />
				))}
			</div>
		)
	}

	if (logs.length === 0) {
		if (error) {
			return (
				<div className='p-4'>
					<QueryError onRetry={onRetry} retrying={retrying} />
				</div>
			)
		}
		return <EmptyState variant="inline" title={emptyTitle} className='h-full min-h-[20rem] px-4 py-0' />
	}

	// Fetch while the reader still has rows to scroll through on a slow connection.
	const loadAhead = (event: UIEvent<HTMLDivElement>) => {
		const { scrollHeight, scrollTop, clientHeight } = event.currentTarget
		if (scrollHeight - scrollTop - clientHeight <= 1000) onLoadMore()
	}
	const cellProps = { affinityTargetNames, isAdmin, onSearchId, onTooltipOpenChange, showIp, t }
	return (
		<div className='absolute inset-0 min-h-[240px]'>
			<LogTooltipProvider>
				{compact ? (
					<div className='flex h-full flex-col'>
						{showUsage && (
							<div aria-hidden='true' className={cn(usageGrid, 'shrink-0 items-center border-b bg-muted/30 py-1 text-right text-xs font-medium text-muted-foreground')}>
								<span>{t('requestLogs.input')}</span>
								<span>{t('requestLogs.output')}</span>
								<span>{t('requestLogs.billingUsageCacheRead')}</span>
								<span>{t('requestLogs.billingUsageCacheWrite')}</span>
							</div>
						)}
						<Virtuoso
							className='min-h-0 flex-1'
							data={logs}
							computeItemKey={(_index, log) => log.id}
							scrollerRef={bindScroller}
							onScrollCapture={loadAhead}
							atTopStateChange={onAtTopChange}
							atTopThreshold={8}
							itemContent={(_index, log) => (
								<CompactLog {...cellProps} log={log} showUsage={showUsage} />
							)}
						/>
					</div>
				) : (
					<TableVirtuoso
						style={{ height: '100%', overflowX: 'auto' }}
						data={logs}
						computeItemKey={(_index, log) => log.id}
						overscan={96}
						scrollerRef={bindScroller}
						onScrollCapture={loadAhead}
						atTopStateChange={onAtTopChange}
						atTopThreshold={8}
						components={tableComponents}
						fixedHeaderContent={() => <RequestLogsTableHeader isAdmin={isAdmin} t={t} />}
						itemContent={(_index, log) => (
							<DesktopLog {...cellProps} log={log} />
						)}
					/>
				)}
			</LogTooltipProvider>
		</div>
	)
}
