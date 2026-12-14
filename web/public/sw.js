const CACHE_NAME = 'velonzb-shell-v2';

self.addEventListener('install', (event) => {
  self.skipWaiting();
  event.waitUntil(
    caches.open(CACHE_NAME).then((cache) => cache.addAll(['/manifest.webmanifest', '/icon.svg']).catch(() => {})),
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE_NAME).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (event) => {
  const url = new URL(event.request.url);
  if (
    event.request.method !== 'GET' ||
    url.pathname.startsWith('/api') ||
    url.pathname.startsWith('/sabnzbd') ||
    url.pathname.startsWith('/metrics') ||
    url.pathname.startsWith('/health')
  ) {
    return;
  }
  const isNav = event.request.mode === 'navigate' || url.pathname === '/' || url.pathname === '/index.html';
  event.respondWith(
    fetch(isNav ? new Request(event.request, { cache: 'no-store' }) : event.request)
      .then((resp) => {
        if (resp.ok && (url.pathname.startsWith('/assets/') || isNav)) {
          const clone = resp.clone();
          caches.open(CACHE_NAME).then((c) => c.put(isNav ? '/' : event.request, clone));
        }
        return resp;
      })
      .catch(() => caches.match(isNav ? '/' : event.request).then((m) => m || caches.match('/'))),
  );
});
