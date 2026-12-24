import { chmod, mkdir, readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { resolveStorageConfig, resolveStorageProvider } from './repo-config.mjs';

// server：只写服务器本地，后台提供手动同步按钮（非自动）。
// repo-auto：服务器主存储 + 非草稿文章/设置自动同步到所选平台（GitHub/CNB），并由服务器重建。
// repo：直接读写所选平台仓库，由平台构建发布。
const VALID_MODES = new Set(['server', 'repo-auto', 'repo']);
const VALID_PROVIDERS = new Set(['github', 'cnb']);

function normalizeMirror(value) {
  const mirror = String(value || '').trim().toLowerCase();
  return mirror === 'github' || mirror === 'cnb' ? mirror : '';
}

function normalizeProvider(value) {
  return String(value || '').trim().toLowerCase() === 'cnb' ? 'cnb' : 'github';
}

function canonicalMode(value) {
  const raw = String(value || '').trim();
  if (raw === 'server-github') return 'repo-auto';
  if (raw === 'github') return 'repo';
  return raw;
}

function settingsFile(env) {
  const explicit = String(env.WRITING_SITE_SETTINGS_FILE || '').trim();
  if (explicit) return explicit;
  const root = String(env.WRITING_SERVER_ROOT || env.CONTENT_ROOT || '').trim();
  return root ? path.join(root, 'site-settings.json') : '';
}

function providerConfigFromEnv(env, provider) {
  const cfg = resolveStorageConfig({ ...env, WRITING_STORAGE_PROVIDER: provider });
  return { provider, repo: cfg.repo, branch: cfg.branch, token: cfg.token, tokenReady: cfg.tokenReady };
}

function publicProviderConfig(env, provider) {
  const cfg = providerConfigFromEnv(env, provider);
  return { repo: cfg.repo, branch: cfg.branch, tokenReady: cfg.tokenReady };
}

function applyProviderEnv(env, provider, override = {}) {
  const repo = String(override.repo || '').trim();
  const branch = String(override.branch || '').trim();
  const token = String(override.token || '').trim();
  if (provider === 'cnb') {
    if (repo) env.CNB_REPO = repo;
    if (branch) env.CNB_BRANCH = branch;
    if (token) env.CNB_TOKEN = token;
  } else {
    if (repo) env.WRITING_GITHUB_REPO = repo;
    if (branch) env.WRITING_GITHUB_BRANCH = branch;
    if (token) {
      env.GITHUB_TOKEN = token;
      env.GH_TOKEN = token;
    }
  }
}

export function getSiteSettings(env = process.env) {
  const storageMode = String(env.WRITING_STORAGE_MODE || '').trim().toLowerCase() === 'server' ? 'server' : 'repo';
  const mirror = storageMode === 'server' ? normalizeMirror(env.WRITING_REPO_MIRROR) : '';
  const provider = resolveStorageProvider(env);
  const activeRepo = publicProviderConfig(env, provider);
  let mode = 'repo';
  if (storageMode === 'server') mode = mirror ? 'repo-auto' : 'server';
  return {
    mode,
    storageMode,
    mirror: mirror || null,
    provider,
    repo: activeRepo.repo,
    branch: activeRepo.branch,
    tokenReady: activeRepo.tokenReady,
    providers: {
      github: publicProviderConfig(env, 'github'),
      cnb: publicProviderConfig(env, 'cnb'),
    },
    buildEnabled: Boolean(String(env.SITE_BUILD_COMMAND || '').trim()),
  };
}

function buildTargetEnv(env, mode, provider, override) {
  const next = { ...env };
  applyProviderEnv(next, provider, override);
  if (mode === 'server') {
    next.WRITING_STORAGE_MODE = 'server';
    next.WRITING_REPO_MIRROR = 'none';
    if (provider) next.WRITING_STORAGE_PROVIDER = provider;
  } else if (mode === 'repo-auto') {
    next.WRITING_STORAGE_MODE = 'server';
    next.WRITING_REPO_MIRROR = provider;
    next.WRITING_STORAGE_PROVIDER = provider;
  } else {
    next.WRITING_STORAGE_MODE = 'repo';
    next.WRITING_REPO_MIRROR = 'none';
    next.WRITING_STORAGE_PROVIDER = provider;
  }
  return next;
}

async function readSavedSettings(env) {
  const file = settingsFile(env);
  if (!file) return {};
  try {
    const parsed = JSON.parse(await readFile(file, 'utf8'));
    return parsed && typeof parsed === 'object' ? parsed : {};
  } catch (error) {
    if (error?.code !== 'ENOENT') console.warn('[blog-admin] 读取站点设置失败:', error?.message || error);
    return {};
  }
}

export async function loadSiteSettings(env = process.env) {
  const saved = await readSavedSettings(env);
  const mode = canonicalMode(saved.mode);
  if (!VALID_MODES.has(mode)) return getSiteSettings(env);
  const provider = VALID_PROVIDERS.has(String(saved.provider || '').toLowerCase())
    ? String(saved.provider).toLowerCase()
    : resolveStorageProvider(env);
  const override = saved.providers?.[provider] || {};
  const next = buildTargetEnv(env, mode, provider, override);
  try {
    if (mode !== 'server') {
      const cfg = resolveStorageConfig(next);
      if (!cfg.validRepo || !cfg.token) {
        throw new Error('保存的仓库或 Token 配置已失效');
      }
    }
    Object.assign(env, next);
  } catch (error) {
    console.warn('[blog-admin] 恢复站点部署方式失败，保留环境变量默认配置:', error?.message || error);
  }
  return getSiteSettings(env);
}

export async function saveSiteSettings(env, payload) {
  const mode = canonicalMode(payload?.mode);
  if (!VALID_MODES.has(mode)) {
    throw Object.assign(new Error('不支持的部署方式'), { status: 400 });
  }
  const saved = await readSavedSettings(env);
  const provider = payload?.provider !== undefined
    ? normalizeProvider(payload.provider)
    : VALID_PROVIDERS.has(String(saved.provider || '').toLowerCase())
      ? String(saved.provider).toLowerCase()
      : (mode === 'server' && !saved.provider ? resolveStorageProvider(env) : resolveStorageProvider(env));
  const override = {
    ...(saved.providers?.[provider] || {}),
  };
  if (typeof payload?.repo === 'string' && payload.repo.trim()) override.repo = payload.repo.trim();
  if (typeof payload?.branch === 'string' && payload.branch.trim()) override.branch = payload.branch.trim();
  if (typeof payload?.token === 'string' && payload.token.trim()) override.token = payload.token.trim();

  const next = buildTargetEnv(env, mode, provider, override);
  if (mode !== 'server') {
    const cfg = resolveStorageConfig(next);
    const label = provider === 'cnb' ? 'CNB' : 'GitHub';
    if (!cfg.validRepo) {
      throw Object.assign(new Error(`请填写 ${label} 仓库地址（格式 org/repo）`), { status: 400 });
    }
    if (!cfg.token) {
      throw Object.assign(new Error(`未配置 ${label} Token，请填写访问令牌后再切换`), { status: 400 });
    }
  }

  const snapshot = { ...env };
  Object.assign(env, next);
  const file = settingsFile(env);
  try {
    if (file) {
      await mkdir(path.dirname(file), { recursive: true });
      const providers = {
        ...(saved.providers || {}),
        [provider]: override,
      };
      await writeFile(file, `${JSON.stringify({ mode, provider, providers }, null, 2)}\n`, { encoding: 'utf8', mode: 0o600 });
      await chmod(file, 0o600).catch(() => {});
    }
  } catch (error) {
    for (const key of Object.keys(env)) {
      if (!(key in snapshot)) delete env[key];
    }
    Object.assign(env, snapshot);
    throw Object.assign(new Error(`保存站点设置失败：${error?.message || '未知错误'}`), { status: 500 });
  }
  return getSiteSettings(env);
}
