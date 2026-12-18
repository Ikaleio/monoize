import { useContext, useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useSearchParams } from 'react-router-dom'
import { CircleHelp, Plus, SearchX, Server } from 'lucide-react'
import { Virtuoso, type VirtuosoHandle } from 'react-virtuoso'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import { ConfirmDeleteDialog } from '@/components/ui/confirm-delete-dialog'
import { TableToolbarSearch } from '@/components/ui/data-table-shell'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { QueryError } from '@/components/ui/query-error'
import type { MonoizeChannel, Provider } from '@/lib/api'
import { toastApiError } from '@/lib/api-error'
import { DashboardScrollParentContext } from '@/lib/dashboard-scroll'
import {
	useProviders,
	useDashboardGroups,
	useModelMetadata,
	useModelPrices,
	useSettings,
	useTransformRegistry,
	deleteProviderOptimistic,
	updateProviderOptimistic,
	reorderProviders,
	setChannelEnabledOptimistic
} from '@/lib/swr'
import { AnimatedButton, PageWrapper, motion, transitions } from '@/components/ui/motion'
import { EmptyState } from '@/components/ui/empty-state'
import { PageHeader } from '@/components/ui/page-header'
import { CardsPageSkeleton } from '@/components/ui/page-skeleton'
import { ChannelTestProvider } from './providers/ChannelTestDialog'
import { ProviderCard } from './providers/ProviderCard'
import { ProviderDialog } from './providers/ProviderDialog'
import { DEFAULT_REASONING_SUFFIX_MAP } from './providers/shared'
import { indexProviders, searchProviders } from './providers/search'
import { useMediaQuery } from '@/hooks/use-media-query'

export function ProvidersPage() {
	return (
		<ChannelTestProvider>
			<ProvidersPageContent />
		</ChannelTestProvider>
	)
}

function NoProviderMatches({ context: query }: { context: string }) {
	const { t } = useTranslation()
	return (
		<EmptyState
			variant='inline'
			icon={<SearchX aria-hidden />}
			title={t('common.noMatchesTitle')}
			description={t('common.noMatchesDescription', { query })}
		/>
	)
}

function ProvidersPageContent() {
	const { t } = useTranslation()
	const [searchParams, setSearchParams] = useSearchParams()
	const {
		data: providersData,
		error: providersError,
		isLoading,
		isValidating,
		mutate: reloadProviders
	} = useProviders({ refreshInterval: 10000 })
	const providers = useMemo(() => providersData ?? [], [providersData])
	const { data: settings } = useSettings()
	const { data: transformRegistry = [], isLoading: transformRegistryLoading } = useTransformRegistry()
	const { data: modelMetadata } = useModelMetadata()
	const { data: modelPrices = [] } = useModelPrices()
	const reasoningSuffixMap = settings?.reasoning_suffix_map ?? DEFAULT_REASONING_SUFFIX_MAP
	const [search, setSearch] = useState('')
	const query = search.trim()
	const scrollParent = useContext(DashboardScrollParentContext)
	const toolbar = useRef<HTMLDivElement>(null)
	const list = useRef<VirtuosoHandle>(null)
	const [expanded, setExpanded] = useState(() => new Set<string>())
	const canDrag = useMediaQuery('(pointer: fine)') && providers.length > 1 && !query
	const [createOpen, setCreateOpen] = useState(false)
	const [editProvider, setEditProvider] = useState<Provider | null>(null)
	const [deleteTarget, setDeleteTarget] = useState<Provider | null>(null)
	const [draggingProviderId, setDraggingProviderId] = useState<string | null>(null)
	const [focusRequest, setFocusRequest] = useState<{
		providerId: string
		channelId: string | null
		index: number
	} | null>(null)
	const hasGroups = useMemo(() => providers.some(provider => provider.group_ids.length > 0), [providers])
	const { data: groups } = useDashboardGroups(hasGroups)
	const groupNames = useMemo(() => new Map(groups?.map(group => [group.id, group.name])), [groups])
	const metadataById = useMemo(
		() => new Map(modelMetadata?.map(item => [item.model_id, item])),
		[modelMetadata]
	)
	const directory = useMemo(() => indexProviders(providers, groupNames), [providers, groupNames])
	const results = useMemo(() => searchProviders(directory, query), [directory, query])

	const changeSearch = (next: string) => {
		setSearch(next)
		scrollParent?.scrollTo({ top: 0 })
	}
	const toggleExpanded = (id: string) =>
		setExpanded(current => {
			const next = new Set(current)
			if (next.has(id)) next.delete(id)
			else next.add(id)
			return next
		})

	// PL12e: apply `?provider=&channel=` once (state adjusted during render), then drop the params.
	const deepLinkProvider = searchParams.get('provider')
	const deepLinkChannel = searchParams.get('channel')
	const deepLinkKey =
		deepLinkProvider && providersData !== undefined ? `${deepLinkProvider}\n${deepLinkChannel ?? ''}` : null
	const [appliedDeepLink, setAppliedDeepLink] = useState<string | null>(null)
	if (deepLinkProvider && providersData !== undefined && deepLinkKey !== appliedDeepLink) {
		setAppliedDeepLink(deepLinkKey)
		const index = providersData.findIndex(provider => provider.id === deepLinkProvider)
		if (index >= 0) {
			setSearch('')
			setExpanded(current => new Set(current).add(deepLinkProvider))
			setFocusRequest({ providerId: deepLinkProvider, channelId: deepLinkChannel, index })
		}
	}
	if (!deepLinkKey && appliedDeepLink) setAppliedDeepLink(null)
	useEffect(() => {
		if (!focusRequest || !scrollParent) return
		list.current?.scrollToIndex({
			index: focusRequest.index,
			align: 'start',
			offset: -(toolbar.current?.offsetHeight ?? 0)
		})
		const timer = window.setTimeout(() => setFocusRequest(null), 2000)
		return () => window.clearTimeout(timer)
	}, [focusRequest, scrollParent])
	useEffect(() => {
		if (deepLinkKey === null) return
		setSearchParams(
			current => {
				const next = new URLSearchParams(current)
				next.delete('provider')
				next.delete('channel')
				return next
			},
			{ replace: true }
		)
	}, [deepLinkKey, setSearchParams])

	const applyOrder = async (next: Provider[]) => {
		try {
			await reorderProviders(next)
		} catch (error) {
			toastApiError(error, t, t('providers.reorderFailed'))
		}
	}

	const moveProvider = (from: number, to: number) => {
		if (to < 0 || to >= providers.length || from === to) return
		const next = [...providers]
		const [item] = next.splice(from, 1)
		next.splice(to, 0, item)
		void applyOrder(next)
	}

	const endDrag = () => setDraggingProviderId(null)

	const handleDrop = (targetProviderId: string) => {
		const from = providers.findIndex(provider => provider.id === draggingProviderId)
		const to = providers.findIndex(provider => provider.id === targetProviderId)
		endDrag()
		if (from >= 0 && to >= 0) moveProvider(from, to)
	}

	const confirmDelete = async () => {
		if (!deleteTarget) return
		const target = deleteTarget
		try {
			await deleteProviderOptimistic(target.id, providers)
			toast.success(t('providers.deleteSuccess', { name: target.name }))
		} catch (error) {
			toastApiError(error, t, t('providers.deleteFailed'))
		}
	}

	// PL12c: immediate toggle with an undo action instead of a confirmation.
	const handleToggle = async (provider: Provider, enabled: boolean) => {
		let updated: Provider
		try {
			updated = await updateProviderOptimistic(provider.id, { enabled, expected_updated_at: provider.updated_at }, providers)
		} catch (error) {
			toastApiError(error, t, t('providers.toggleFailed', { name: provider.name }))
			return
		}
		toast.success(
			enabled ? t('providers.enabledToast', { name: provider.name }) : t('providers.disabledToast', { name: provider.name }),
			{
				action: {
					label: t('providers.undo'),
					onClick: () => {
						updateProviderOptimistic(provider.id, { enabled: !enabled, expected_updated_at: updated.updated_at }, providers).catch(error =>
							toastApiError(error, t, t('providers.toggleFailed', { name: provider.name }))
						)
					}
				}
			}
		)
	}

	const handleToggleChannel = async (provider: Provider, channel: MonoizeChannel, enabled: boolean) => {
		try {
			await setChannelEnabledOptimistic(provider.id, channel.id, enabled, provider.updated_at)
		} catch (error) {
			toastApiError(error, t, t('providers.channelToggleFailed', { name: channel.name }))
		}
	}

	if (isLoading) {
		return (
			<PageWrapper instant className='space-y-6'>
				<CardsPageSkeleton headerActions={1} gridClassName='sm:grid-cols-1 lg:grid-cols-1' count={4} />
			</PageWrapper>
		)
	}

	const header = (
		<motion.div
			className='max-md:hidden'
			initial={{ opacity: 0, y: -10 }}
			animate={{ opacity: 1, y: 0 }}
			transition={transitions.normal}
		>
			<PageHeader
				title={t('providers.title')}
				description={
					hasGroups
						? `${t('providers.description')} ${t('providers.descriptionGroups')}`
						: t('providers.description')
				}
				actions={
					providersError && !providersData ? undefined : (
						<AnimatedButton>
							<Button onClick={() => setCreateOpen(true)} className='max-[375px]:size-11'>
								<Plus data-icon='inline-start' aria-hidden='true' />
								<span className='max-[375px]:sr-only'>{t('providers.addProvider')}</span>
							</Button>
						</AnimatedButton>
					)
				}
			/>
		</motion.div>
	)

	const errorState = providersError ? (
		<QueryError onRetry={reloadProviders} retrying={isValidating} stale={providersData !== undefined} />
	) : null

	if (providersError && !providersData) {
		return (
			<PageWrapper className='space-y-6'>
				{header}
				{errorState}
			</PageWrapper>
		)
	}

	return (
		<PageWrapper instant>
			<div ref={toolbar} className='sticky top-0 z-10 flex flex-col gap-2 bg-background pb-2 md:gap-4 md:pb-4'>
				{header}
				{errorState}
				{providers.length > 0 && (
					<div className='flex items-center gap-2'>
						<TableToolbarSearch
							containerClassName='min-w-0 flex-1'
							className='focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50'
							placeholder={t('providers.searchPlaceholder')}
							aria-label={t('providers.searchPlaceholder')}
							autoComplete='off'
							spellCheck={false}
							value={search}
							onChange={event => changeSearch(event.target.value)}
							onClear={() => changeSearch('')}
							onKeyDown={event => {
								if (event.key === 'Escape' && !event.nativeEvent.isComposing) changeSearch('')
							}}
						/>
						<Popover>
							<PopoverTrigger asChild>
								<Button type='button' variant='ghost' size='icon' aria-label={t('requestLogs.searchHelp')}>
									<CircleHelp />
								</Button>
							</PopoverTrigger>
							<PopoverContent
								align='end'
								collisionPadding={12}
								className='w-96 max-w-[calc(100vw-1.5rem)] space-y-2 text-sm'
							>
								<p>{t('providers.searchHelp')}</p>
								<code className='block rounded-md bg-muted p-2 text-xs'>
									provider:"US West" channel:primary model:gpt type:responses
								</code>
								<p className='font-mono text-xs'>provider_id: · channel_id: · group: · host:</p>
								<p className='font-mono text-xs'>is:enabled / disabled / active / unpriced</p>
								<p className='font-mono text-xs'>status:healthy / unhealthy / disabled / no_traffic</p>
							</PopoverContent>
						</Popover>
						<span role='status' className='shrink-0 text-sm tabular-nums text-muted-foreground'>
							{results.rows.length} / {providers.length}
						</span>
					</div>
				)}
			</div>
			{providersData !== undefined && providers.length === 0 && (
				<motion.div
					initial={{ opacity: 0, scale: 0.95 }}
					animate={{ opacity: 1, scale: 1 }}
					transition={transitions.normal}
				>
					<EmptyState
						variant='card'
						icon={<Server className='size-10' aria-hidden='true' />}
						title={t('providers.noProviders')}
					/>
				</motion.div>
			)}

			{providers.length > 0 && scrollParent && (
				<Virtuoso
					ref={list}
					customScrollParent={scrollParent}
					defaultItemHeight={82}
					context={query}
					components={{ EmptyPlaceholder: NoProviderMatches }}
					data={results.rows}
					computeItemKey={(_, row) => row.provider.id}
					itemContent={(_, row) => (
						<ProviderCard
							provider={row.provider}
							channels={results.channelsFor(row)}
							expanded={expanded.has(row.provider.id)}
							onExpand={toggleExpanded}
							index={row.index}
							total={providers.length}
							onEdit={setEditProvider}
							onDelete={setDeleteTarget}
							onMove={query ? undefined : moveProvider}
							onToggle={handleToggle}
							onToggleChannel={handleToggleChannel}
							canDrag={canDrag}
							onDragStart={setDraggingProviderId}
							onDrop={handleDrop}
							onDragEnd={endDrag}
							modelMetadataById={metadataById}
							groupNameById={groupNames}
							globalProbeModel={settings?.monoize_active_probe_model}
							globalProbeStream={settings?.monoize_active_probe_stream}
							highlightChannelId={
								focusRequest?.providerId === row.provider.id ? focusRequest.channelId : null
							}
						/>
					)}
				/>
			)}

			<ProviderDialog
				open={createOpen}
				onOpenChange={setCreateOpen}
				mode='create'
				current={null}
				providers={providers}
				transformRegistry={transformRegistry}
				transformRegistryLoading={transformRegistryLoading}
				modelMetadata={modelMetadata ?? []}
				modelPrices={modelPrices}
				reasoningSuffixMap={reasoningSuffixMap}
				settings={settings}
			/>

			<ProviderDialog
				open={!!editProvider}
				onOpenChange={open => {
					if (!open) setEditProvider(null)
				}}
				mode='edit'
				current={editProvider}
				providers={providers}
				transformRegistry={transformRegistry}
				transformRegistryLoading={transformRegistryLoading}
				modelMetadata={modelMetadata ?? []}
				modelPrices={modelPrices}
				reasoningSuffixMap={reasoningSuffixMap}
				settings={settings}
			/>

			<ConfirmDeleteDialog
				open={deleteTarget !== null}
				onOpenChange={open => {
					if (!open) setDeleteTarget(null)
				}}
				title={t('providers.deleteConfirm')}
				description={
					deleteTarget?.live_usage && deleteTarget.live_usage.rpm > 0
						? `${t('providers.deleteConfirmDesc', { name: deleteTarget.name })} ${t('providers.deleteConfirmTraffic', { count: deleteTarget.live_usage.rpm })}`
						: t('providers.deleteConfirmDesc', { name: deleteTarget?.name })
				}
				onConfirm={confirmDelete}
			/>
		</PageWrapper>
	)
}
