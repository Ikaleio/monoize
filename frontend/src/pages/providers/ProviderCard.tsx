import { useMediaQuery } from '@/hooks/use-media-query'
import { RowAction } from '@/components/ui/row-action'
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
	AlertTriangle,
	ArrowDown,
	ArrowUp,
	ChevronRight,
	GripVertical,
	Layers,
	Loader2,
	Pencil,
	Radio,
	ChevronDown,
	Trash2,
	Zap
} from 'lucide-react'
import { AnimatePresence } from 'framer-motion'
import { Virtuoso, type VirtuosoHandle } from 'react-virtuoso'
import { toast } from 'sonner'
import { mutate } from 'swr'
import { BadgeOverflowList } from '@/components/BadgeOverflowList'
import { StackedModelList } from '@/components/StackedModelList'
import { Badge } from '@/components/ui/badge'
import { Card, CardContent, CardHeader } from '@/components/ui/card'
import { motion } from '@/components/ui/motion'
import { Separator } from '@/components/ui/separator'
import { StatusBadge } from '@/components/ui/status'
import { Switch } from '@/components/ui/switch'
import {
	Tooltip,
	TooltipContent,
	TooltipProvider,
	TooltipTrigger
} from '@/components/ui/tooltip'
import { api } from '@/lib/api'
import { toastApiError } from '@/lib/api-error'
import { cn } from '@/lib/utils'
import { SWR_KEYS } from '@/lib/swr'
import type {
	ModelMetadataRecord,
	MonoizeChannel,
	Provider
} from '@/lib/api'
import { channelTestFailureHttpLabel, useChannelTests } from './channel-test-context'
import {
	ChannelRuntimeStatus,
	ProviderModelRuntimeBadge
} from './ProviderRuntimeStatus'
import {
	PROVIDER_CHANNEL_OVERVIEW_ROW_HEIGHT,
	PROVIDER_TYPE_CONFIG,
	providerRoutingSummary,
	resolveQuickTestModel
} from './shared'

type ProviderCardProps = {
	provider: Provider
	channels: MonoizeChannel[]
	expanded: boolean
	onExpand: (id: string) => void
	index: number
	total: number
	onEdit: (provider: Provider) => void
	onDelete: (provider: Provider) => void
	onMove?: (from: number, to: number) => void
	onToggle: (provider: Provider, enabled: boolean) => void
	onToggleChannel: (provider: Provider, channel: MonoizeChannel, enabled: boolean) => void
	canDrag: boolean
	onDragStart: (providerId: string) => void
	onDrop: (providerId: string) => void
	onDragEnd: () => void
	modelMetadataById: ReadonlyMap<string, ModelMetadataRecord>
	groupNameById: ReadonlyMap<string, string>
	globalProbeModel?: string | null
	globalProbeStream?: boolean
	highlightChannelId: string | null
}


export function ProviderCard({
	provider,
	channels,
	expanded,
	onExpand,
	index,
	total,
	onEdit,
	onDelete,
	onMove,
	onToggle,
	onToggleChannel,
	canDrag,
	onDragStart,
	onDrop,
	onDragEnd,
	modelMetadataById,
	groupNameById,
	globalProbeModel,
	globalProbeStream,
	highlightChannelId
}: ProviderCardProps) {
	const { t, i18n } = useTranslation()
	const { openTest } = useChannelTests()
	const compact = useMediaQuery('(max-width: 639px)')
	const numberFormatter = useMemo(
		() => new Intl.NumberFormat(i18n.resolvedLanguage ?? i18n.language, { maximumFractionDigits: 0 }),
		[i18n.resolvedLanguage, i18n.language]
	)
	const contentId = useId()
	const channelListRef = useRef<VirtuosoHandle>(null)
	const [quickTestingChannelId, setQuickTestingChannelId] = useState<string | null>(null)
	const highlightIndex = highlightChannelId ? channels.findIndex(channel => channel.id === highlightChannelId) : -1
	const revealChannel = useCallback((row: HTMLDivElement | null) => {
		row?.scrollIntoView({ block: 'nearest' })
	}, [])

	useEffect(() => {
		if (highlightIndex >= 0) channelListRef.current?.scrollToIndex({ index: highlightIndex, align: 'center' })
	}, [highlightIndex])

	const modelEntries = useMemo(
		() => expanded ? Array.from(new Set(channels.flatMap(channel => Object.keys(channel.models)))).sort() : [],
		[expanded, channels]
	)
	const unpricedModelIdSet = useMemo(
		() => new Set(provider.unpriced_model_ids ?? []),
		[provider.unpriced_model_ids]
	)
	const modelRuntimeStatusById = useMemo(
		() => new Map(expanded ? provider.model_runtime_statuses?.map(status => [status.model, status]) : undefined),
		[expanded, provider.model_runtime_statuses]
	)
	const attentionModelCount = useMemo(
		() =>
			(provider.model_runtime_statuses ?? []).filter(
				status =>
					status.availability_status !== 'healthy' ||
					status.pricing_status !== 'complete'
			).length || unpricedModelIdSet.size,
		[provider.model_runtime_statuses, unpricedModelIdSet]
	)
	const unavailableModelCount = useMemo(
		() =>
			(provider.model_runtime_statuses ?? []).filter(
				status => status.availability_status === 'unavailable'
			).length,
		[provider.model_runtime_statuses]
	)
	const totalWeight = useMemo(
		() => provider.channels.reduce((sum, channel) => sum + (channel.enabled && channel.weight > 0 ? channel.weight : 0), 0),
		[provider.channels]
	)

	const headerBadges = useMemo(() => {
		const channelTypeLabel = Array.from(new Set(channels.map(channel => PROVIDER_TYPE_CONFIG[channel.provider_type]?.label ?? channel.provider_type)))
			.sort()
			.join(' / ')
		const outlineItem = (key: string, label: string) => ({
			key,
			collapsed: (
				<Badge variant='outline' className='max-w-[10rem] text-xs'>
					<span className='truncate'>{label}</span>
				</Badge>
			),
			full: (
				<Badge variant='outline' className='max-w-none text-xs'>
					<span className='whitespace-nowrap'>{label}</span>
				</Badge>
			)
		})
		const attentionVariant = unavailableModelCount > 0 ? 'destructive' : 'warning'
		return [
			...(channelTypeLabel ? [outlineItem('channel-types', channelTypeLabel)] : []),
			...(attentionModelCount > 0 ?
				[{
					key: 'model-attention',
					collapsed: (
						<StatusBadge variant={attentionVariant}>
							<AlertTriangle className='h-3 w-3 mr-1 shrink-0' />
							{t('providers.modelsRequireAttention', { count: attentionModelCount })}
						</StatusBadge>
					),
					full: (
						<StatusBadge variant={attentionVariant}>
							{unavailableModelCount === 0 ? t('providers.modelsRequireAttention', { count: attentionModelCount }) : t('providers.modelAttentionSummary', {
								count: attentionModelCount,
								unavailable: unavailableModelCount
							})}
						</StatusBadge>
					)
				}]
			: 	[]),
			...provider.group_ids.map(groupId => outlineItem(`group-${groupId}`, groupNameById.get(groupId) ?? `${groupId.slice(0, 8)}…`))
		]
	}, [attentionModelCount, groupNameById, channels, provider.group_ids, t, unavailableModelCount])

	const handleQuickTest = async (channel: MonoizeChannel, model: string) => {
		setQuickTestingChannelId(channel.id)
		try {
			const result = await api.testChannel(provider.id, channel.id)
			if (result.success) {
				toast.success(t('providers.quickTestPassed', { channel: channel.name, ms: result.latency_ms }), { description: result.model ?? model })
			} else {
				const title = t('providers.quickTestFailed', { channel: channel.name })
				const httpLabel = channelTestFailureHttpLabel(t, result.http_status, result.stream)
				toast.error(httpLabel ? `${title} · ${httpLabel}` : title, { description: result.error ?? result.model ?? model })
			}
		} catch (error) {
			toastApiError(error, t, t('providers.quickTestFailed', { channel: channel.name }))
		} finally {
			setQuickTestingChannelId(null)
			mutate(SWR_KEYS.PROVIDERS)
		}
	}

	const weightText = (channel: MonoizeChannel) => {
		const models = t('providers.modelCount', { count: Object.keys(channel.models ?? {}).length })
		const share = channel.enabled && channel.weight > 0 && totalWeight > 0
			? Math.round((channel.weight / totalWeight) * 100)
			: null
		const weight = share == null
			? t('providers.weightValue', { weight: channel.weight })
			: t('providers.weightShare', { weight: channel.weight, percent: share })
		return `${models} · ${weight}`
	}

	return (
		<div className='pb-2 md:pb-4'>
			<TooltipProvider delayDuration={300}>
			<Card
				onDragOver={event => {
					if (canDrag) event.preventDefault()
				}}
				onDrop={event => {
					if (!canDrag) return
					event.preventDefault()
					onDrop(provider.id)
				}}
			>
				<CardHeader className={cn('py-3 max-md:space-y-0 max-md:px-3 max-md:py-1.5', expanded && 'pb-4')}>
					<div className='flex flex-col items-stretch justify-between gap-3 max-md:gap-1 lg:flex-row lg:items-center'>
						<div className='flex min-w-0 items-center gap-3 max-md:flex-wrap max-md:gap-1 lg:flex-1'>
							<Tooltip>
								<TooltipTrigger asChild>
									<button
										type='button'
										draggable={canDrag}
										onDragStart={event => {
											event.dataTransfer.effectAllowed = 'move'
											event.dataTransfer.setData('text/plain', provider.id)
											onDragStart(provider.id)
										}}
										onDragEnd={onDragEnd}
										aria-label={t('providers.dragHandle', { name: provider.name })}
										className={cn(
											'shrink-0 rounded-sm text-muted-foreground/50 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
											canDrag ? 'cursor-grab hover:text-muted-foreground' : 'hidden'
										)}
									>
										<GripVertical className='h-4 w-4' aria-hidden='true' />
									</button>
								</TooltipTrigger>
								<TooltipContent>{t('providers.dragHint')}</TooltipContent>
							</Tooltip>
							<button
								type='button'
								aria-expanded={expanded}
								aria-controls={expanded ? contentId : undefined}
								onClick={() => onExpand(provider.id)}
								className='flex min-w-0 max-md:min-h-11 max-md:flex-1 md:max-w-[50%] md:shrink-0 items-center gap-2 rounded-sm text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring'
							>
								<motion.span
									animate={{ rotate: expanded ? 90 : 0 }}
									transition={{ duration: 0.15 }}
									className='shrink-0'
								>
									<ChevronRight className='h-4 w-4 text-muted-foreground' aria-hidden='true' />
								</motion.span>
								<span className='min-w-0 text-base font-semibold tracking-tight [overflow-wrap:anywhere] max-md:text-sm'>
									{provider.name}
									{!provider.enabled && <span className='ml-2 text-xs font-normal text-muted-foreground md:hidden'>{t('providers.statusDisabled')}</span>}
								</span>
							</button>
							<div className='flex items-center gap-2 min-w-0 flex-wrap max-md:order-last max-md:basis-full'>
								{channels !== provider.channels && channels.length > 0 && (
									<span className='max-w-full truncate text-sm text-muted-foreground'>
										{channels[0].name}{channels.length > 1 && ` +${channels.length - 1}`}
									</span>
								)}
								{!provider.enabled ? <Badge className='max-md:hidden' variant='secondary'>{t('providers.statusDisabled')}</Badge> : null}
								<BadgeOverflowList
									items={headerBadges}
									visibleCount={compact ? 2 : 3}
									ariaLabel={t('providers.metadataBadgesAria', { name: provider.name })}
									contentClassName='max-w-[min(28rem,calc(100vw-2rem))]'
								/>
								<span className='hidden md:inline text-sm text-muted-foreground'>
									[{providerRoutingSummary(index, provider.max_retries, t)}]
								</span>
							</div>
							<Switch className='md:hidden' aria-label={t('providers.providerEnabledAria', { name: provider.name })} checked={provider.enabled} onCheckedChange={value => onToggle(provider, value)} />
						</div>
						<div className='flex w-full flex-wrap items-center gap-4 max-md:gap-1 max-md:justify-between lg:w-auto lg:shrink-0 lg:flex-nowrap'>
								<Tooltip>
									<TooltipTrigger asChild>
										<div
											tabIndex={0}
											role='group'
											aria-label={t('providers.liveUsageLabel', { name: provider.name })}
											className='grid shrink-0 cursor-help grid-cols-[auto_auto] gap-x-1.5 rounded-sm text-left font-mono text-xs font-normal leading-5 text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background max-md:flex max-md:flex-wrap max-md:[&>span:nth-child(2)]:mr-2 md:w-40 md:grid-cols-[2.5rem_minmax(0,1fr)] md:gap-x-2 md:text-sm'
										>
											<span>{t('providers.liveRpm')}</span>
											<span className='tabular-nums [overflow-wrap:anywhere]'>
												{provider.live_usage == null ? '—' : numberFormatter.format(provider.live_usage.rpm)}
											</span>
											<span>{t('providers.liveTpm')}</span>
											<span className='tabular-nums [overflow-wrap:anywhere]'>
												{provider.live_usage == null ? '—' : numberFormatter.format(provider.live_usage.tpm)}
											</span>
										</div>
									</TooltipTrigger>
									<TooltipContent align='start' className='max-w-[min(24rem,calc(100vw-2rem))]'>
										{t('providers.liveUsageHelp')}
									</TooltipContent>
								</Tooltip>
								<div className='hidden md:flex items-center gap-2'>
									<Switch
										aria-label={t('providers.providerEnabledAria', { name: provider.name })}
										checked={provider.enabled}
										onCheckedChange={value => onToggle(provider, value)}
									/>
								</div>
								<div className={cn('flex items-center gap-0.5 sm:gap-1', !expanded && 'max-md:hidden')}>
									{total > 1 && onMove && (
										<>
											<RowAction label={t('groups.moveUpItem', { name: provider.name })} disabled={index === 0} onClick={() => onMove(index, index - 1)}>
												<ArrowUp />
											</RowAction>
											<RowAction label={t('groups.moveDownItem', { name: provider.name })} disabled={index === total - 1} onClick={() => onMove(index, index + 1)}>
												<ArrowDown />
											</RowAction>
											<Separator orientation='vertical' className='h-7 mx-1 sm:h-6' />
										</>
									)}
									<RowAction label={t('common.editItem', { name: provider.name })} onClick={() => onEdit(provider)}>
										<Pencil />
									</RowAction>
									<RowAction label={t('common.deleteItem', { name: provider.name })} onClick={() => onDelete(provider)} destructive>
										<Trash2 />
									</RowAction>
								</div>
						</div>
					</div>
					{expanded && <p className='py-1 text-xs text-muted-foreground md:hidden'>{providerRoutingSummary(index, provider.max_retries, t)}</p>}
				</CardHeader>
				<AnimatePresence initial={false}>
					{expanded && (
						<motion.div
							id={contentId}
							initial={{ height: 0, opacity: 0 }}
							animate={{ height: 'auto', opacity: 1 }}
							exit={{ height: 0, opacity: 0 }}
							transition={{ duration: 0.2, ease: 'easeInOut' }}
							style={{ overflow: 'hidden' }}
						>
							<CardContent className='space-y-5 pt-2'>
								<div>
									<div className='mb-3 flex items-center gap-2'>
										<Layers className='size-4 text-muted-foreground' aria-hidden='true' />
										<h4 className='text-sm font-medium'>
											{t('providers.modelsSection')}
										</h4>
										<Badge variant='secondary' className='text-xs'>
											{modelEntries.length}
										</Badge>
									</div>
									<StackedModelList className='mt-1'>
										{modelEntries.map(model => (
											<div key={model} className='min-w-0 max-w-full shrink-0'>
												<ProviderModelRuntimeBadge
													model={model}
													metadata={modelMetadataById.get(model)}
													status={modelRuntimeStatusById.get(model)}
													highlightUnpriced={unpricedModelIdSet.has(model)}
												/>
											</div>
										))}
									</StackedModelList>
								</div>

								<div>
									<div className='mb-3 flex items-center gap-2'>
										<Radio className='size-4 text-muted-foreground' aria-hidden='true' />
										<h4 className='text-sm font-medium'>
											{t('providers.channelsSection')}
										</h4>
										<Badge variant='secondary' className='text-xs'>
											{channels.length}
										</Badge>
									</div>
									<div className='overflow-hidden rounded-lg border'>
										<Virtuoso
											ref={channelListRef}
											initialTopMostItemIndex={highlightIndex >= 0 ? { index: highlightIndex, align: 'center' } : 0}
											style={{
												height: compact
													? Math.min(channels.length * 108, 324)
													: Math.min(channels.length * PROVIDER_CHANNEL_OVERVIEW_ROW_HEIGHT, 190)
											}}
											data={channels}
											computeItemKey={(_index, channel) => channel.id}
											itemContent={(_index, channel) => {
												const models = Object.keys(channel.models ?? {}).sort()
												const quickModel = resolveQuickTestModel(channel, provider, globalProbeModel)
												return (
													<div
														ref={highlightChannelId === channel.id ? revealChannel : undefined}
														className={cn(
															'flex min-h-[108px] flex-col justify-center gap-1 border-b px-3 py-1.5 text-sm transition-colors last:border-b-0 hover:bg-muted/50 sm:min-h-10 sm:flex-row sm:items-center sm:gap-3',
															highlightChannelId === channel.id && 'bg-muted/50'
														)}
													>
														<span className='flex min-w-0 items-center gap-3'>
															<ChannelRuntimeStatus
																channel={channel}
																perModelCircuitBreak={provider.per_model_circuit_break}
															/>
															<span className='min-w-0 truncate font-medium'>
																{channel.name}
															</span>
															<span className='hidden min-w-0 truncate font-mono text-sm text-muted-foreground sm:inline'>
																{channel.base_url}
															</span>
														</span>
														<span className='flex flex-wrap items-center justify-between gap-x-2 gap-y-1 sm:ml-auto sm:shrink-0 sm:flex-nowrap sm:gap-3'>
															<span className='inline-flex h-11 items-center overflow-hidden rounded-md border sm:h-7'>
																<Tooltip>
																	<TooltipTrigger asChild>
																		<button
																			type='button'
																			className='flex items-center gap-1.5 px-2.5 h-full text-sm font-medium hover:bg-muted/80 transition-colors disabled:opacity-50 disabled:pointer-events-none border-r cursor-pointer'
																			disabled={quickTestingChannelId === channel.id || !quickModel}
																			onClick={() => quickModel && handleQuickTest(channel, quickModel)}
																		>
																			{quickTestingChannelId === channel.id ?
																				<Loader2 className='h-3 w-3 animate-spin' aria-hidden='true' />
																			: 	<Zap className='h-3 w-3' aria-hidden='true' />}
																			{t('providers.quickTest')}
																		</button>
																	</TooltipTrigger>
																	<TooltipContent>
																		{quickModel ? t('providers.quickTestModel', { model: quickModel }) : t('providers.quickTestNoModel')}
																	</TooltipContent>
																</Tooltip>
																<Tooltip>
																	<TooltipTrigger asChild>
																		<button
																			type='button'
																			className='flex items-center justify-center w-11 sm:w-7 h-full hover:bg-muted/80 transition-colors cursor-pointer'
																			aria-label={t('providers.testSelectModels')}
																			onClick={() => openTest({
																				providerId: provider.id,
																				providerName: provider.name,
																				channelId: channel.id,
																				channelName: channel.name,
																				providerType: channel.provider_type,
																				modelOverrides: channel.model_overrides,
																				initialStream: channel.active_probe_stream_override ?? provider.active_probe_stream_override ?? globalProbeStream ?? true,
																				models
																			})}
																		>
																			<ChevronDown className='h-3.5 w-3.5 text-muted-foreground' aria-hidden='true' />
																		</button>
																	</TooltipTrigger>
																	<TooltipContent>{t('providers.testSelectModels')}</TooltipContent>
																</Tooltip>
															</span>
															<span className='text-xs text-muted-foreground max-sm:order-first max-sm:basis-full'>
																{weightText(channel)}
															</span>
															<Switch
																aria-label={t('providers.channelEnabledAria', { name: channel.name })}
																checked={channel.enabled}
																onCheckedChange={value => onToggleChannel(provider, channel, value)}
															/>
														</span>
													</div>
												)
											}}
										/>
									</div>
								</div>
							</CardContent>
						</motion.div>
					)}
				</AnimatePresence>
			</Card>
			</TooltipProvider>
		</div>
	)
}
