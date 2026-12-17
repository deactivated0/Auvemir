// Cache only the application's own static shell. Audio is stored in IndexedDB
// after the user opts in, and remote audio is never cached here.
const CACHE = "auvemir-shell-0.5.0";
const scope = new URL(self.registration.scope);
function shellUrl(value) {
    const url = new URL(value, scope);
    return url.origin === scope.origin && url.pathname.startsWith(scope.pathname) &&
        (url.pathname === scope.pathname || /\.(html|js|wasm|css|woff2?)$/.test(url.pathname));
}
self.addEventListener("install", event => {
    event.waitUntil(caches.open(CACHE).then(cache => cache.addAll([
        "./", "./pkg/auvemir_web.js", "./pkg/auvemir_web_bg.wasm"
    ])));
});
self.addEventListener("activate", event => {
    event.waitUntil(caches.keys().then(keys => Promise.all(keys
        .filter(key => key.startsWith("auvemir-shell-") && key !== CACHE)
        .map(key => caches.delete(key)))).then(() => self.clients.claim()));
});
self.addEventListener("message", event => {
    if (event.data?.type !== "CACHE_SHELL" || !Array.isArray(event.data.urls)) return;
    const urls = event.data.urls.slice(0, 100).filter(shellUrl);
    event.waitUntil(caches.open(CACHE).then(cache => Promise.allSettled(urls.map(url => cache.add(url)))));
});
self.addEventListener("fetch", event => {
    if (event.request.method !== "GET" || !shellUrl(event.request.url)) return;
    event.respondWith((async () => {
        const cache = await caches.open(CACHE);
        if (event.request.mode === "navigate") {
            try { return await fetch(event.request); }
            catch (_) { return await cache.match("./") || Response.error(); }
        }
        const cached = await cache.match(event.request);
        if (cached) return cached;
        const response = await fetch(event.request);
        if (response.ok) await cache.put(event.request, response.clone());
        return response;
    })());
});
