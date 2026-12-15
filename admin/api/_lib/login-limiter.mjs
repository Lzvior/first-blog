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

export function loginClient(request, env = process.env) {
  // Trust platform-injected client IP headers only on their respective platforms.
  const vercelIp = env.VERCEL === '1' ? request.headers.get('x-vercel-forwarded-for')?.trim() : '';
  const cfIp = request.headers.get('cf-connecting-ip')?.trim() || '';
  const proxied = vercelIp || cfIp;
  return (isIP(proxied || '') && proxied) || request.clientAddress || 'unknown';
}
