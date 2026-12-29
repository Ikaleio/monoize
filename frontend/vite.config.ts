import { defineConfig, loadEnv, mergeConfig, type UserConfig } from 'vite'
import react from '@vitejs/plugin-react'
import * as features from './src/features/index.ts'
import { desktopConfig } from './vite.desktop.ts'
import { inlineFeatures } from './vite.features.ts'

export default defineConfig(({ mode }) => {
	const env = loadEnv(mode, process.cwd(), '')
	const apiTarget = env.VITE_API_TARGET || 'http://127.0.0.1:8080'
	const config: UserConfig = {
		plugins: [react()],
		resolve: {
			alias: {
				'@': import.meta.dirname + '/src'
			}
		},
		build: {
			// Preserve Vite 7's browser baseline.
			target: ['chrome107', 'edge107', 'firefox104', 'safari16'],
			chunkSizeWarningLimit: 1000,
			rolldownOptions: {
				output: {
					codeSplitting: {
						// Claim stable dependencies first, then group only the static
						// entry graph. A catch-all shared chunk pulls lazy routes into login.
						groups: [
							{
								name: 'framework',
								tags: ['$initial'],
								test: /node_modules[\\/](?:react|react-dom|react-router|react-router-dom|scheduler|framer-motion)[\\/]/
							},
							{ name: 'locales', test: /src[\\/]locales[\\/]/ },
							{ name: 'app', tags: ['$initial'] },
							{ name: 'login', test: /src[\\/]pages[\\/]login\.tsx$/ },
							{ name: 'prettier', test: /node_modules[\\/]prettier[\\/]/ },
							{ name: 'ai', test: /node_modules[\\/]ai[\\/]/ }
						]
					}
				}
			}
		},
		server: {
			allowedHosts: ['localhost', '127.0.0.1', '::1'],
			proxy: {
				'/api': {
					target: apiTarget,
					changeOrigin: false
				}
			}
		}
	}
	return mergeConfig(config, mode === 'desktop' ? desktopConfig : { plugins: [inlineFeatures(features)] })
})
