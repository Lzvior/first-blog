import {
  createHash,
  createHmac,
  randomBytes,
  scryptSync,
  timingSafeEqual,
} from 'node:crypto';

const SESSION_TTL_MS = 7 * 24 * 60 * 60 * 1000;
const SCRYPT_PREFIX = 'scrypt$';
const SCRYPT_N = 16384;
const SCRYPT_R = 8;
const SCRYPT_P = 1;
const SCRYPT_KEYLEN = 32;
const SCRYPT_MAXMEM = 128 * 1024 * 1024;
const HEX_SHA256_RE = /^[a-f0-9]{64}$/i;

export const SESSION_COOKIE = 'writing_session';
export const MAX_IMAGE_BYTES = 3 * 1024 * 1024;
// A 3 MiB image occupies 4 MiB after base64, plus JSON metadata.
export const MAX_REQUEST_BYTES = 4 * 1024 * 1024 + 16 * 1024;

export function hashPassword(password) {
  if (!password || typeof password !== 'string') {
    throw new Error('密码不能为空');
  }
  const salt = randomBytes(16);
  const derived = scryptSync(password, salt, SCRYPT_KEYLEN, {
    N: SCRYPT_N,
    r: SCRYPT_R,
    p: SCRYPT_P,
    maxmem: SCRYPT_MAXMEM,
  });
  return `scrypt$${SCRYPT_N}$${SCRYPT_R}$${SCRYPT_P}$${salt.toString('base64url')}$${derived.toString('base64url')}`;
}

function verifyScryptHash(password, encoded) {
  const parts = String(encoded || '').split('$');
  if (parts.length !== 6 || parts[0] !== 'scrypt') return false;
  const [, nRaw, rRaw, pRaw, saltRaw, hashRaw] = parts;
  const N = Number(nRaw);
  const r = Number(rRaw);
  const p = Number(pRaw);
  if (
    !Number.isInteger(N) ||
    N < 1024 ||
    N > 1 << 20 ||
    (N & (N - 1)) !== 0 ||
    !Number.isInteger(r) ||
    r < 1 ||
    r > 32 ||
    !Number.isInteger(p) ||
    p < 1 ||
    p > 16 ||
    128 * N * r > SCRYPT_MAXMEM ||
    !/^[A-Za-z0-9_-]+$/.test(saltRaw) ||
    !/^[A-Za-z0-9_-]+$/.test(hashRaw)
  ) {
    return false;
  }
  const salt = Buffer.from(saltRaw, 'base64url');
  const expected = Buffer.from(hashRaw, 'base64url');
  if (salt.length < 8 || expected.length < 16 || expected.length > 128) {
    return false;
  }
  try {
    const derived = scryptSync(password, salt, expected.length, {
      N,
      r,
      p,
      maxmem: SCRYPT_MAXMEM,
    });
    return derived.length === expected.length && timingSafeEqual(derived, expected);
  } catch {
    return false;
  }
}

function verifySha256Hex(password, expectedHex) {
  const normalized = String(expectedHex || '').trim().toLowerCase();
  if (!HEX_SHA256_RE.test(normalized)) return false;
  const expected = Buffer.from(normalized, 'utf8');
  const given = Buffer.from(
    createHash('sha256').update(password).digest('hex'),
    'utf8',
  );
  return given.length === expected.length && timingSafeEqual(given, expected);
}

export function resolvePasswordHash(env = process.env) {
  return env.WRITING_PASSWORD
    ? createHash('sha256').update(env.WRITING_PASSWORD).digest('hex')
    : String(env.WRITING_PASSWORD_HASH || '').trim();
}
export function verifyPassword(password, env = process.env) {
  if (!password || typeof password !== 'string') return false;
  const configured = resolvePasswordHash(env);
  if (!configured) return false;
  if (configured.startsWith(SCRYPT_PREFIX)) {
    return verifyScryptHash(password, configured);
  }
  return verifySha256Hex(password, configured);
}
export function resolveSessionSecret(env = process.env) {
  return env.WRITING_SESSION_SECRET || `firefly-writing-session:${resolvePasswordHash(env)}`;
}
export function signSession(env = process.env, ttlMs = SESSION_TTL_MS) {
  const payload = Buffer.from(JSON.stringify({ exp: Date.now() + ttlMs })).toString('base64url');
  return `${payload}.${createHmac('sha256', resolveSessionSecret(env)).update(payload).digest('base64url')}`;
}
export function verifySession(token, env = process.env) {
  if (!resolvePasswordHash(env) || typeof token !== 'string') return false;
  const parts = token.split('.');
  if (parts.length !== 2 || !parts.every(part => /^[A-Za-z0-9_-]+$/.test(part))) return false;
  const [payload, signature] = parts;
  const expected = createHmac('sha256', resolveSessionSecret(env)).update(payload).digest();
  const given = Buffer.from(signature, 'base64url');
  if (given.length !== expected.length || !timingSafeEqual(given, expected)) return false;
  try { const data = JSON.parse(Buffer.from(payload, 'base64url').toString('utf8')); return Number.isFinite(data.exp) && data.exp > Date.now(); }
  catch { return false; }
}
export function cookieSession(headers) {
  const cookie = headers instanceof Headers ? headers.get('cookie') : headers?.cookie;
  const value = String(cookie || '').split(';').map(part => part.trim()).find(part => part.startsWith(`${SESSION_COOKIE}=`));
  return value ? value.slice(SESSION_COOKIE.length + 1) : '';
}
export function sessionCookie(token, secure = true) {
  return `${SESSION_COOKIE}=${token || ''}; Path=/api/writing/; HttpOnly; SameSite=Strict; Max-Age=${token ? SESSION_TTL_MS / 1000 : 0}${secure ? '; Secure' : ''}`;
}
export function requireSameOrigin(headers, expectedOrigin) {
  const origin = headers instanceof Headers ? headers.get('origin') : headers?.origin;
  const site = headers instanceof Headers ? headers.get('sec-fetch-site') : headers?.['sec-fetch-site'];
  if (origin !== expectedOrigin || site === 'cross-site') throw Object.assign(new Error('写请求来源无效，请从本站后台重试'), { status: 403 });
}
export function assertRequestSize(text) {
  if (Buffer.byteLength(text) > MAX_REQUEST_BYTES) throw Object.assign(new Error('请求体过大，图片上限为 3 MiB'), { status: 413 });
}
