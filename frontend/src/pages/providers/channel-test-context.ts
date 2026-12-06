import { createContext, useContext } from 'react'
import type { TFunction } from 'i18next'
import type { ChannelModelOverride, ProviderType } from '@/lib/api'

// CP-FE-9: client-side concurrency cap for "concurrent" runs, shown in the UI.
export const CHANNEL_TEST_CONCURRENCY = 5

export type ModelTestResult = {
	status: 'testing' | 'passed' | 'failed'
	latency_ms?: number
	http_status?: number | null
	stream?: boolean
	error_code?: string | null
	error_type?: string | null
	error?: string
}

export function channelTestFailureHttpLabel(t: TFunction, status: number | null | undefined, stream: boolean): string | null {
	if (status == null) return null
	if (status < 200 || status > 299) return `HTTP ${status}`
	return t(stream ? 'providers.testStreamErrorHttp' : 'providers.testResponseBodyErrorHttp', { status })
}

export type RunMode = 'sequential' | 'concurrent'

export type ChannelTestRun = {
	results: Partial<Record<string, ModelTestResult>>
	running: RunMode | 'single' | null
	lastMode: RunMode
}

export type ChannelTestTarget = {
	providerId: string
	providerName: string
	channelId: string
	channelName: string
	providerType: ProviderType
	modelOverrides: ChannelModelOverride[]
	initialStream: boolean
	models: string[]
}

export type ChannelTestContextValue = {
	runs: Record<string, ChannelTestRun>
	openTest: (target: ChannelTestTarget) => void
	start: (target: ChannelTestTarget, models: string[], mode: RunMode | 'single', stream: boolean) => void
	stop: (channelId: string) => void
}

export const ChannelTestContext = createContext<ChannelTestContextValue | null>(null)

export function useChannelTests() {
	const value = useContext(ChannelTestContext)
	if (!value) throw new Error('useChannelTests must be used inside ChannelTestProvider')
	return value
}
