// Script for offline.html, the page the service worker shows when the Mac
// can't be reached before the app itself is cached. A separate file because
// the Mac's Content-Security-Policy allows no inline scripts.
;(() => {
  const read = (key) => {
    try {
      return localStorage.getItem(key)
    } catch {
      return null
    }
  }
  let theme = 'system'
  try {
    theme = JSON.parse(read('palmlite.settings') || '{}').theme || 'system'
  } catch {}
  const light = theme === 'light' || (theme === 'system' && matchMedia('(prefers-color-scheme: light)').matches)
  if (light) {
    document.documentElement.classList.add('light')
    document.querySelector('meta[name="theme-color"]').setAttribute('content', '#eef0f3')
  }

  const name = read('palmlite.hostName')
  if (name) {
    document.getElementById('title').textContent = `Can’t reach ${name}`
    document.getElementById('awake').textContent = `${name} is on and awake`
  }

  const retry = document.getElementById('retry')
  let checking = false
  async function check(manual) {
    if (checking) return
    checking = true
    if (manual) retry.classList.add('busy')
    const abort = new AbortController()
    const timer = setTimeout(() => abort.abort(), 3000)
    try {
      const response = await fetch('/api/info', { cache: 'no-store', signal: abort.signal })
      if (response.ok) return location.reload()
    } catch {
      // Still unreachable.
    } finally {
      clearTimeout(timer)
      checking = false
      setTimeout(() => retry.classList.remove('busy'), 600)
    }
  }
  retry.addEventListener('click', () => check(true))
  setInterval(() => document.visibilityState === 'visible' && check(false), 4000)
  addEventListener('online', () => check(false))
  document.addEventListener('visibilitychange', () => document.visibilityState === 'visible' && check(false))
})()
