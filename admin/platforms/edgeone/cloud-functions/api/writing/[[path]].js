import { handleWritingRequest } from '../../../../../api/_lib/writing-handler.mjs';

export async function onRequest(context) {
  const env = context.env || process.env;
  const rawPath = context.params?.path;
  const routeOverride = Array.isArray(rawPath)
    ? rawPath.join('/')
    : typeof rawPath === 'string'
      ? rawPath
      : undefined;
  return handleWritingRequest(context.request, env, { routeOverride });
}
