const REPO_PATTERN = /^[\w.-]+\/[\w.-]+$/;

export function resolveStorageProvider(env = process.env) {
  const explicit = String(env.WRITING_STORAGE_PROVIDER || '')
    .trim()
    .toLowerCase();
  if (explicit === 'cnb' || explicit === 'github') return explicit;

  const hasCnb = Boolean(
    String(env.CNB_REPO || '').trim() || String(env.CNB_TOKEN || '').trim(),
  );
  const hasGithub = Boolean(
    String(env.WRITING_GITHUB_REPO || '').trim() ||
      String(env.GITHUB_TOKEN ?? env.GH_TOKEN ?? '').trim() ||
      (env.VERCEL_GIT_REPO_OWNER && env.VERCEL_GIT_REPO_SLUG),
  );
  if (hasCnb && !hasGithub) return 'cnb';
  return 'github';
}

export function resolveRepo(env = process.env, provider = resolveStorageProvider(env)) {
  if (provider === 'cnb') {
    return String(env.CNB_REPO || '').trim();
  }
  const explicit = String(env.WRITING_GITHUB_REPO || '').trim();
  if (explicit) return explicit;
  if (env.VERCEL_GIT_REPO_OWNER && env.VERCEL_GIT_REPO_SLUG) {
    return `${env.VERCEL_GIT_REPO_OWNER}/${env.VERCEL_GIT_REPO_SLUG}`;
  }
  return '';
}

export function resolveBranch(env = process.env, provider = resolveStorageProvider(env)) {
  if (provider === 'cnb') {
    return String(env.CNB_BRANCH || env.WRITING_GITHUB_BRANCH || '').trim() || 'main';
  }
  return String(env.WRITING_GITHUB_BRANCH || '').trim();
}

export function resolveToken(env = process.env, provider = resolveStorageProvider(env)) {
  if (provider === 'cnb') {
    return String(env.CNB_TOKEN || '').trim();
  }
  return String(env.GITHUB_TOKEN ?? env.GH_TOKEN ?? '').trim();
}

export function resolveStorageConfig(env = process.env) {
  const provider = resolveStorageProvider(env);
  const repo = resolveRepo(env, provider);
  const branch = resolveBranch(env, provider);
  const token = resolveToken(env, provider);
  return {
    provider,
    repo,
    branch,
    token,
    tokenReady: Boolean(token),
    username: String(env.CNB_USERNAME || '').trim() || 'cnb',
    authorName: String(env.GIT_AUTHOR_NAME || '').trim() || 'Firefly Admin',
    authorEmail: String(env.GIT_AUTHOR_EMAIL || '').trim() || 'admin@firefly.local',
    validRepo: REPO_PATTERN.test(repo),
  };
}

export function buildSessionInfo(env = process.env, extra = {}) {
  const cfg = resolveStorageConfig(env);
  const server = String(env.WRITING_STORAGE_MODE || '').trim().toLowerCase() === 'server';
  const mirror = server ? String(env.WRITING_REPO_MIRROR || '').trim().toLowerCase() : '';
  return {
    authenticated: true,
    mode: 'deployed',
    storage: server ? 'server' : 'repo',
    mirror: mirror && !['0', 'none', 'off', 'false'].includes(mirror) ? mirror : null,
    provider: cfg.provider,
    repo: cfg.repo,
    branch: cfg.branch,
    tokenReady: cfg.tokenReady,
    ...extra,
  };
}
