import type { MonoizeChannel, Provider, ProviderType } from '@/lib/api'
import { effectiveChannelStatus, PROVIDER_TYPE_CONFIG } from './shared'

function apiType(type: ProviderType) {
	const config = PROVIDER_TYPE_CONFIG[type]
	return `${type}\n${config.label}\n${config.path}`
}

function channelIndex(channel: MonoizeChannel) {
	const models: string[] = []
	for (const [model, entry] of Object.entries(channel.models)) {
		models.push(model)
		if (entry.redirect) models.push(entry.redirect)
	}
	const types = [apiType(channel.provider_type), channel.chat_dialect, channel.responses?.dialect]
	for (const override of channel.model_overrides ?? []) {
		if (override.api_type)
			types.push(apiType(override.api_type), override.chat_dialect, override.responses?.dialect)
	}
	// Do not index URL credentials, query parameters, headers or proxy settings.
	const host = URL.canParse(channel.base_url) ? new URL(channel.base_url).hostname : ''
	return {
		channel,
		id: channel.id.toLowerCase(),
		name: channel.name.toLowerCase(),
		model: models.join('\n').toLowerCase(),
		type: types.join('\n').toLowerCase(),
		host,
		status: effectiveChannelStatus(channel.enabled, channel.weight, channel._health_status ?? 'healthy')
	}
}

/** Normalize searchable fields once per SWR snapshot, not once per keystroke. */
export function indexProviders(providers: Provider[], groups: ReadonlyMap<string, string>) {
	return providers.map((provider, index) => ({
		provider,
		index,
		id: provider.id.toLowerCase(),
		name: provider.name.toLowerCase(),
		group: (provider.group_ids ?? [])
			.map(id => `${id}\n${groups.get(id) ?? ''}`)
			.join('\n')
			.toLowerCase(),
		channels: provider.channels.map(channelIndex)
	}))
}

type Row = ReturnType<typeof indexProviders>[number]
type Channel = ReturnType<typeof channelIndex>
type Term = { field: string; value: string }

function matchesProvider(row: Row, { field, value }: Term) {
	switch (field) {
		case 'provider_id':
			return row.id.includes(value)
		case 'provider':
			return row.name.includes(value) || row.id.includes(value)
		case 'group':
			return row.group.includes(value)
		case 'is':
			switch (value) {
				case 'enabled':
					return row.provider.enabled
				case 'disabled':
					return !row.provider.enabled
				case 'active':
					return (row.provider.live_usage?.rpm ?? 0) > 0
				case 'unpriced':
					return (row.provider.unpriced_model_count ?? 0) > 0
				default:
					return false
			}
		case '':
			return row.name.includes(value) || row.id.includes(value) || row.group.includes(value)
		default:
			return false
	}
}

function matchesChannel(channel: Channel, { field, value }: Term) {
	switch (field) {
		case 'channel_id':
			return channel.id.includes(value)
		case 'channel':
			return channel.name.includes(value) || channel.id.includes(value)
		case 'model':
			return channel.model.includes(value)
		case 'api':
		case 'api_type':
		case 'type':
			return channel.type.includes(value)
		case 'host':
			return channel.host.includes(value)
		case 'status':
			return channel.status === value
		case '':
			return (
				channel.name.includes(value) ||
				channel.id.includes(value) ||
				channel.type.includes(value) ||
				channel.model.includes(value) ||
				channel.host.includes(value)
			)
		default:
			return false
	}
}

const prefix = /^(provider|provider_id|channel|channel_id|model|api|api_type|type|host|group|is|status):/

/** All non-Provider terms must match one Channel. Never pass a partial Provider to a mutation. */
export function searchProviders(rows: Row[], query: string) {
	const terms: Term[] = []
	for (const word of query.toLowerCase().match(/(?:[^\s"]+|"[^"]*"?)+/g) ?? []) {
		const match = prefix.exec(word)
		const value = word.slice(match?.[0].length ?? 0).replaceAll('"', '')
		if (value) terms.push({ field: match?.[1] ?? '', value })
	}
	if (!terms.length) return { rows, channelsFor: (row: Row) => row.provider.channels }
	const match = (row: Row, channel?: Channel) =>
		terms.every(term => matchesProvider(row, term) || (channel && matchesChannel(channel, term)))
	return {
		rows: rows.filter(row => match(row) || row.channels.some(channel => match(row, channel))),
		// Build the matching sublist only for mounted cards.
		channelsFor: (row: Row) =>
			match(row)
				? row.provider.channels
				: row.channels.filter(channel => match(row, channel)).map(entry => entry.channel)
	}
}
