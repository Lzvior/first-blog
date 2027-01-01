import { isIP } from 'node:net';

// Process-local fallback. Distributed deployments also need a shared/WAF limit.
export function createLoginLimiter({ limit = 10, windowMs = 15 * 60 * 1000, maxClients = 1000, now = Date.now } = {}) {
  const clients = new Map();
  return {
    consume(client) {
      const time = now();
      for (const [key, value] of clients) if (value.expires <= time) clients.delete(key);
      let state = clients.get(client);
      if (!state) {
        if (clients.size >= maxClients) return Math.max(1, Math.ceil(windowMs / 1000));
        state = { attempts: 0, expires: time + windowMs };
        clients.set(client, state);
      }
      if (state.attempts >= limit) return Math.max(1, Math.ceil((state.expires - time) / 1000));
      state.attempts++;
      return 0;
    },
  };
}

function validIp(value) {
  const ip = String(value || '').trim();
  return isIP(ip) ? ip : '';
}

function extractTrustedForwardedIp(headerValue) {
  // Behind a single reverse proxy (e.g. nginx proxy_add_x_forwarded_for),
  // the rightmost valid IP is the one appended by the proxy and cannot be spoofed by the client.
  const entries = String(headerValue || '')
    .split(',')
    .map(part => part.trim())
    .filter(Boolean);
  for (let i = entries.length - 1; i >= 0; i--) {
    if (isIP(entries[i])) return entries[i];
  }
  return '';
}

function isTruthyFlag(value) {
  return ['1', 'true', 'yes', 'on'].includes(String(value || '').trim().toLowerCase());
}

function isCloudflareRuntime(env) {
  return (
    env.CF_PAGES === '1' ||
    isTruthyFlag(env.TRUST_CF_HEADERS) ||
    globalThis.navigator?.userAgent === 'Cloudflare-Workers'
  );
}

export function loginClient(request, env = process.env, { clientAddress } = {}) {
  // Trust platform-injected client IP headers only on their respective platforms.
  const vercelIp = env.VERCEL === '1' ? validIp(request.headers.get('x-vercel-forwarded-for')) : '';
  const cfIp = isCloudflareRuntime(env) ? validIp(request.headers.get('cf-connecting-ip')) : '';
  const trustProxy = isTruthyFlag(env.TRUST_PROXY_HEADERS);
  const realIp = trustProxy ? validIp(request.headers.get('x-real-ip')) : '';
  const forwardedIp = trustProxy ? extractTrustedForwardedIp(request.headers.get('x-forwarded-for')) : '';
  const fallback = validIp(clientAddress ?? request.clientAddress);
  return vercelIp || cfIp || realIp || forwardedIp || fallback || 'unknown';
}
