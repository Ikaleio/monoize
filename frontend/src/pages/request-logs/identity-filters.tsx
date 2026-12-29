import { useId, useMemo, useRef, useState } from 'react'
import type { TFunction } from 'i18next'
import { useTranslation } from 'react-i18next'
import { Check, ChevronDown, Search } from 'lucide-react'
import { Virtuoso, type VirtuosoHandle } from 'react-virtuoso'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { QueryError } from '@/components/ui/query-error'
import { Skeleton } from '@/components/ui/skeleton'
import * as features from '@/features'
import type { ApiKey, User } from '@/lib/api'
import { useApiKeys, useUserApiKeys, useUsers } from '@/lib/swr'
import { cn } from '@/lib/utils'
import { keyName } from '../api-keys/key-form-state'
import type { LogTerms } from './search'

type Item = Pick<User, 'id' | 'username' | 'email'> | Pick<ApiKey, 'id' | 'name' | 'key_prefix'>
const rowHeight = 36
const itemLabel = (item: Item, t: TFunction) => ('username' in item ? item.username : keyName(item, t))
const itemValue = (item: Item) => ('username' in item ? item.username : item.id)
const itemDetail = (item: Item) => ('username' in item ? item.email : item.key_prefix)

interface PickerProps {
	kind: 'user' | 'key'
	items: readonly Item[]
	value: string
	selectedLabel: string
	disabledReason?: string
	loading: boolean
	retry?: () => unknown
	onOpenChange?: (open: boolean) => void
	onChange: (value: string) => void
}

function FilterPicker({
	kind,
	items,
	value,
	selectedLabel,
	disabledReason,
	loading,
	retry,
	onOpenChange,
	onChange
}: PickerProps) {
	const { t } = useTranslation()
	const [open, setOpen] = useState(false)
	const [search, setSearch] = useState('')
	const [active, setActive] = useState(0)
	const list = useRef<VirtuosoHandle>(null)
	const id = useId()
	const user = kind === 'user'
	const label = t(user ? 'requestLogs.filterUsername' : 'requestLogs.filterToken')
	const all = t(user ? 'requestLogs.filterUsernamePlaceholder' : 'requestLogs.allTokens')
	const placeholder = t(user ? 'users.searchPlaceholder' : features.groups ? 'apiKeys.searchPlaceholder' : 'apiKeys.searchKeys')
	const title = disabledReason || (value ? selectedLabel : all)
	const query = search.trim().toLowerCase()
	const matches = useMemo(
		() =>
			query
				? items.filter(
						item =>
							itemLabel(item, t).toLowerCase().includes(query) ||
							itemDetail(item)?.toLowerCase().includes(query) ||
							item.id.toLowerCase().includes(query)
					)
				: items,
		[items, query, t]
	)
	// The unfiltered list starts with “All”. Do not copy the directory to prepend it.
	const offset = query ? 0 : 1
	const count = matches.length + offset
	const changeOpen = (next: boolean) => {
		setOpen(next)
		onOpenChange?.(next)
		if (!next) {
			setSearch('')
			setActive(0)
		}
	}
	const select = (index: number) => {
		const next = index < offset ? '' : itemValue(matches[index - offset])
		if (next !== value) onChange(next)
		changeOpen(false)
	}

	return (
		<Popover open={open} onOpenChange={changeOpen}>
			<PopoverTrigger asChild>
				<Button
					type='button'
					variant='outline'
					aria-label={`${label}: ${title}`}
					title={title}
					disabled={!!disabledReason}
					className='min-w-0 flex-1 basis-36 justify-between px-3 font-normal data-[state=open]:border-ring data-[state=open]:ring-[3px] data-[state=open]:ring-ring/50 sm:w-40 sm:flex-none'
				>
					<span className='truncate'>{title}</span>
					<ChevronDown aria-hidden className='opacity-50' />
				</Button>
			</PopoverTrigger>
			<PopoverContent
				align='start'
				collisionPadding={12}
				aria-label={label}
				className='w-[min(20rem,calc(100vw-1.5rem))] p-0'
			>
				<div className='flex items-center gap-2 border-b px-3'>
					<Search aria-hidden className='size-4 shrink-0 text-muted-foreground' />
					<input
						role='combobox'
						aria-expanded='true'
						aria-controls={id}
						aria-autocomplete='list'
						aria-activedescendant={active < count ? `${id}-${active}` : undefined}
						className='h-10 min-w-0 flex-1 bg-transparent text-sm outline-none placeholder:text-muted-foreground'
						placeholder={placeholder}
						aria-label={placeholder}
						autoComplete='off'
						spellCheck={false}
						value={search}
						onChange={event => {
							setSearch(event.target.value)
							setActive(0)
							list.current?.scrollTo({ top: 0 })
						}}
						onKeyDown={event => {
							if (event.nativeEvent.isComposing || !count) return
							if (event.key === 'Enter' && active < count) {
								event.preventDefault()
								select(active)
							} else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
								event.preventDefault()
								const next = Math.max(0, Math.min(count - 1, active + (event.key === 'ArrowDown' ? 1 : -1)))
								setActive(next)
								list.current?.scrollIntoView({ index: next })
							}
						}}
					/>
				</div>
				<div className='p-1' id={id} role='listbox' aria-label={label} aria-busy={loading}>
					{count > 0 && (
						<Virtuoso
							ref={list}
							tabIndex={-1}
							totalCount={count}
							fixedItemHeight={rowHeight}
							rangeChanged={({ startIndex, endIndex }) => {
								setActive(index => (index < startIndex || index > endIndex ? startIndex : index))
							}}
							className='overscroll-contain'
							style={{
								height: `min(${count * rowHeight}px, 16rem, calc(var(--radix-popover-content-available-height) - 3.25rem))`
							}}
							itemContent={index => {
								const item = matches[index - offset]
								const selected = (item ? itemValue(item) : '') === value
								const name = item ? itemLabel(item, t) : all
								const detail = item && itemDetail(item)
								return (
									<div
										role='option'
										id={`${id}-${index}`}
										aria-selected={selected}
										aria-posinset={index + 1}
										aria-setsize={count}
										style={{ height: rowHeight }}
										className={cn(
											'flex cursor-pointer items-center gap-2 rounded-sm px-2 text-sm',
											active === index && 'bg-accent text-accent-foreground'
										)}
										onPointerMove={() => setActive(index)}
										onClick={() => select(index)}
									>
										<Check
											aria-hidden
											className={cn('size-4 shrink-0 text-primary', !selected && 'invisible')}
										/>
										<span className='min-w-0 flex-1 truncate' title={name}>
											{name}
										</span>
										{detail && (
											<span className='max-w-[55%] truncate text-xs text-muted-foreground' title={detail}>
												{detail}
												{!user && '…'}
											</span>
										)}
									</div>
								)
							}}
						/>
					)}
				</div>
				{loading ? (
					<Skeleton className='m-2 h-9' />
				) : retry ? (
					<QueryError onRetry={retry} />
				) : (
					!count && (
						<p role='status' className='pb-4 pt-2 text-center text-sm text-muted-foreground'>
							{t(user ? 'users.noMatchesTitle' : 'apiKeys.noMatchesTitle')}
						</p>
					)
				)}
			</PopoverContent>
		</Popover>
	)
}

interface IdentityFiltersProps {
	isAdmin: boolean
	username: string
	apiKeyId: string
	nameInLog?: string
	onChange: (patch: LogTerms) => void
}

export function IdentityFilters({ isAdmin, username, apiKeyId, nameInLog, onChange }: IdentityFiltersProps) {
	const { t } = useTranslation()
	const [userOpen, setUserOpen] = useState(false)
	const users = useUsers(undefined, isAdmin && (userOpen || !!username))
	const userId = useMemo(
		() => (username ? users.data?.find(item => item.username === username)?.id : null),
		[users.data, username]
	)
	const ownKeys = useApiKeys(undefined, !isAdmin)
	const userKeys = useUserApiKeys(userId ?? null)
	const keys = isAdmin ? userKeys : ownKeys
	const selected = useMemo(
		() => (apiKeyId ? keys.data?.find(key => key.id === apiKeyId) : undefined),
		[apiKeyId, keys.data]
	)
	const selectedLabel = (selected && keyName(selected, t)) || nameInLog || t('requestLogs.selectedToken')
	// A shared link can refer to a deleted key or specify a key without a username.
	const items = useMemo(
		() =>
			apiKeyId && !selected
				? [{ id: apiKeyId, name: selectedLabel, key_prefix: '' }, ...(keys.data ?? [])]
				: (keys.data ?? []),
		[apiKeyId, selected, selectedLabel, keys.data]
	)

	return (
		<>
			{isAdmin && (
				<FilterPicker
					kind='user'
					items={users.data ?? []}
					value={username}
					selectedLabel={username}
					loading={users.isLoading}
					retry={users.error && users.mutate}
					onOpenChange={setUserOpen}
					onChange={next => onChange({ username: next, api_key_id: undefined })}
				/>
			)}
			<FilterPicker
				kind='key'
				items={items}
				value={apiKeyId}
				selectedLabel={selectedLabel}
				disabledReason={isAdmin && !username && !apiKeyId ? t('requestLogs.tokenFilterNeedsUser') : undefined}
				loading={keys.isLoading || (!!username && users.isLoading)}
				retry={username && users.error ? users.mutate : keys.error && keys.mutate}
				onChange={next => onChange({ api_key_id: next })}
			/>
		</>
	)
}
