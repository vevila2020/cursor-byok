import { createContext, useContext, type ReactNode } from 'react'
import { useAppStore } from '../../shared/store/appStore'
import controls from '../../shared/ui/Controls.module.scss'
import styles from './CursorSettings.module.scss'

const CaReady = createContext(false)
const ModelsReady = createContext(false)

export function CursorCaProvider({ children }: { children: ReactNode }) {
	const { cursorHarness } = useAppStore()
	return <CaReady.Provider value={cursorHarness?.ca === 'ready'}>{children}</CaReady.Provider>
}

export function CursorCaGate({
	busy,
	waitingForRefresh,
	onInitialize,
	onRefresh,
	children,
}: {
	busy: boolean
	waitingForRefresh: boolean
	onInitialize: () => void
	onRefresh: () => void
	children: ReactNode
}) {
	const ready = useContext(CaReady)
	const { cursorHarness } = useAppStore()
	const installedLocally = cursorHarness?.ca === 'untrusted'
	return (
		<>
			{!ready && (
				<div className={styles.caNotice}>
					<div className={styles.caNoticeCopy}>
						<strong>
							{installedLocally
								? t('需要在系统中信任本地 CA')
								: t('需要先初始化本地 CA')}
						</strong>
						<span>
							{installedLocally
								? t(
										'信任本地 CA 会更改系统证书信任设置，系统可能要求管理员授权。未信任时仍可查看和编辑已有模型。',
									)
								: t(
										'未初始化 CA 不影响查看和编辑已有模型。初始化 CA 后才能开启 Grok Build 接管。',
									)}
						</span>
					</div>
					<button
						className={controls.primary}
						disabled={busy}
						onClick={waitingForRefresh ? onRefresh : onInitialize}
					>
						{busy
							? t('刷新中…')
							: waitingForRefresh
								? t('我已初始化，刷新')
								: installedLocally
									? t('打开终端安装 CA')
									: t('初始化 CA')}
					</button>
				</div>
			)}
			{children}
		</>
	)
}

export function CursorModelProvider({ children }: { children: ReactNode }) {
	const { models, plugins } = useAppStore()
	const hasConfiguredPlugin = plugins.some((plugin) =>
		plugin.providers.some((provider) => provider.configured),
	)
	return (
		<ModelsReady.Provider value={models.length > 0 || hasConfiguredPlugin}>
			{children}
		</ModelsReady.Provider>
	)
}

export function CursorModelGate({
	busy,
	previewingImport,
	onAdd,
	onImport,
	children,
}: {
	busy: boolean
	previewingImport: boolean
	onAdd: () => void
	onImport: () => void
	children: ReactNode
}) {
	const ready = useContext(ModelsReady)
	if (ready) return children
	return (
		<div className={styles.gate}>
			<strong>{t('还没有可供 Grok Build 使用的模型')}</strong>
			<span>{t('添加模型配置并开启接管后，即可在 Grok Build 中使用 BYOK 模型。')}</span>
			<div className={styles.gateActions}>
				<button className={controls.primary} disabled={busy} onClick={onAdd}>
					{t('添加模型')}
				</button>
				<button className={controls.secondary} disabled={busy} onClick={onImport}>
					{previewingImport ? t('读取中…') : t('导入旧版配置')}
				</button>
			</div>
		</div>
	)
}
