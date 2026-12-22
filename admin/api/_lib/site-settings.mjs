import { mkdir, readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';

const VALID_MODES = new Set(['server', 'server-github', 'github']);

function normalizeMirror(value) {
  const mirror = String(value || '').trim().toLowerCase();
  return mirror === 'github' || mirror === 'cnb' ? mirror : '';
}

function settingsFile(env) {
  const explicit = String(env.WRITING_SITE_SETTINGS_FILE || '').trim();
  if (explicit) return explicit;
  const root = String(env.CONTENT_ROOT || env.WRITING_SERVER_ROOT || '').trim();
  return root ? path.join(root, 'site-settings.json') : '';
}

function repoConfig(env) {
  const provider = String(env.WRITING_STORAGE_PROVIDER || '').trim().toLowerCase() === 'cnb' ? 'cnb' : 'github';
  const repo = provider === 'cnb'
    ? String(env.CNB_REPO || '').trim()
    : String(env.WRITING_GITHUB_REPO || '').trim();
  const branch = provider === 'cnb'
    ? String(env.CNB_BRANCH || env.WRITING_GITHUB_BRANCH || '').trim() || 'main'
    : String(env.WRITING_GITHUB_BRANCH || '').trim();
  const token = provider === 'cnb'
    ? String(env.CNB_TOKEN || '').trim()
    : String(env.GITHUB_TOKEN ?? env.GH_TOKEN ?? '').trim();
  return { provider, repo, branch, tokenReady: Boolean(token) };
}

export function getSiteSettings(env = process.env) {
  const storageMode = String(env.WRITING_STORAGE_MODE || '').trim().toLowerCase() === 'server' ? 'server' : 'repo';
  const mirror = storageMode === 'server' ? normalizeMirror(env.WRITING_REPO_MIRROR) : '';
  const repo = repoConfig(env);
  let mode = 'server';
  if (storageMode === 'server') {
    mode = mirror === 'github' ? 'server-github' : 'server';
  } else {
    mode = repo.provider === 'github' ? 'github' : 'server';
  }
  return {
    mode,
    storageMode,
    mirror: mirror || null,
    provider: repo.provider,
    repo: repo.repo,
    branch: repo.branch,
    tokenReady: repo.tokenReady,
    buildEnabled: Boolean(String(env.SITE_BUILD_COMMAND || '').trim()),
  };
}

function applyMode(env, mode) {
  const repo = repoConfig(env);
  if (mode === 'github' && (!repo.repo || !repo.tokenReady)) {
    throw Object.assign(new Error('GitHub 仓库或 Token 未配置，无法切换到 GitHub 部署方式'), { status: 400 });
  }
  if (mode === 'server-github' && (!repo.repo || !repo.tokenReady)) {
    throw Object.assign(new Error('GitHub 仓库或 Token 未配置，无法开启 GitHub 同步'), { status: 400 });
  }
  if (mode === 'server') {
    env.WRITING_STORAGE_MODE = 'server';
    env.WRITING_REPO_MIRROR = 'none';
    return;
  }
  if (mode === 'server-github') {
    env.WRITING_STORAGE_MODE = 'server';
    env.WRITING_REPO_MIRROR = 'github';
    env.WRITING_STORAGE_PROVIDER = 'github';
    return;
  }
  env.WRITING_STORAGE_MODE = 'repo';
  env.WRITING_REPO_MIRROR = 'none';
  env.WRITING_STORAGE_PROVIDER = 'github';
}

export async function loadSiteSettings(env = process.env) {
  const file = settingsFile(env);
  if (!file) return getSiteSettings(env);
  try {
    const saved = JSON.parse(await readFile(file, 'utf8'));
    if (saved && VALID_MODES.has(saved.mode)) applyMode(env, saved.mode);
  } catch (error) {
    if (error?.code !== 'ENOENT') console.warn('[blog-admin] 读取站点设置失败:', error?.message || error);
  }
  return getSiteSettings(env);
}

export async function saveSiteSettings(env, payload) {
  const mode = String(payload?.mode || '').trim();
  if (!VALID_MODES.has(mode)) {
    throw Object.assign(new Error('不支持的部署方式'), { status: 400 });
  }
  const previous = {
    mode: env.WRITING_STORAGE_MODE,
    mirror: env.WRITING_REPO_MIRROR,
    provider: env.WRITING_STORAGE_PROVIDER,
  };
  applyMode(env, mode);
  const file = settingsFile(env);
  if (file) {
    try {
      await mkdir(path.dirname(file), { recursive: true });
      await writeFile(file, `${JSON.stringify({ mode }, null, 2)}\n`, 'utf8');
    } catch (error) {
      if (previous.mode === undefined) delete env.WRITING_STORAGE_MODE;
      else env.WRITING_STORAGE_MODE = previous.mode;
      if (previous.mirror === undefined) delete env.WRITING_REPO_MIRROR;
      else env.WRITING_REPO_MIRROR = previous.mirror;
      if (previous.provider === undefined) delete env.WRITING_STORAGE_PROVIDER;
      else env.WRITING_STORAGE_PROVIDER = previous.provider;
      throw Object.assign(new Error(`保存站点设置失败：${error?.message || '未知错误'}`), { status: 500 });
    }
  }
  return getSiteSettings(env);
}
