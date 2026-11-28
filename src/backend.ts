/**
 * Make sure there is a core to talk to before React mounts. Inside the desktop app this
 * does nothing. In a plain browser during development it installs the preview mock; the
 * dynamic import keeps that mock out of production bundles.
 */
export async function ensureBackend(): Promise<void> {
  if (import.meta.env.DEV && !('__TAURI_INTERNALS__' in window)) {
    const { installMock } = await import('./mock')
    installMock()
  }
}
