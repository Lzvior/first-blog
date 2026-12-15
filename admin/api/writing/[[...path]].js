import { handleWritingRequest } from '../_lib/writing-handler.mjs';
import { assertRequestSize, MAX_REQUEST_BYTES } from '../_lib/writing-session.mjs';

function createHeaders(headers) {
  if (headers instanceof Headers) return headers;
  const normalized = new Headers();
  if (headers && typeof headers === 'object') {
    for (const [name, value] of Object.entries(headers)) {
      if (value != null) {
        normalized.set(
          name,
          Array.isArray(value) ? value.join(', ') : String(value),
        );
      }
    }
  }
  return normalized;
}

function absoluteRequestUrl(request) {
  const rawUrl = typeof request.url === 'string' && request.url ? request.url : '/';
  if (/^[a-z][a-z\d+\-.]*:\/\//i.test(rawUrl)) return rawUrl;
  const headers = createHeaders(request.headers);
  const host = headers.get('host') || 'localhost';
  const protocol = headers.get('x-forwarded-proto') || 'https';
  return new URL(rawUrl, `${protocol}://${host}`).href;
}

async function readRequestBody(request) {
  if (request.body !== undefined && request.body !== null) {
    if (typeof request.body === 'object' && !Buffer.isBuffer(request.body)) {
      assertRequestSize(JSON.stringify(request.body));
      return request.body;
    }
    const text = Buffer.isBuffer(request.body)
      ? request.body.toString('utf8')
      : String(request.body);
    assertRequestSize(text);
    try {
      return JSON.parse(text);
    } catch {
      return null;
    }
  }
  if (typeof request.on !== 'function') return null;
  const chunks = [];
  let size = 0;
  for await (const chunk of request) {
    size += Buffer.byteLength(chunk);
    if (size > MAX_REQUEST_BYTES) {
      throw Object.assign(new Error('请求体过大，图片上限为 3 MiB'), { status: 413 });
    }
    chunks.push(Buffer.from(chunk));
  }
  try {
    return JSON.parse(Buffer.concat(chunks).toString('utf8'));
  } catch {
    return null;
  }
}

function adaptNodeRequest(request) {
  return {
    clientAddress: request.socket?.remoteAddress,
    url: absoluteRequestUrl(request),
    method: String(request.method || 'GET').toUpperCase(),
    headers: createHeaders(request.headers),
    json: () => readRequestBody(request),
  };
}

async function sendResponse(response, res) {
  if (!res) return response;
  res.statusCode = response.status;
  response.headers.forEach((value, name) => res.setHeader?.(name, value));
  const body = await response.text();
  if (typeof res.end === 'function') {
    res.end(body);
    return undefined;
  }
  if (typeof res.send === 'function') return res.send(body);
  return undefined;
}

export default async function handler(request, response) {
  const isFetchRequest = response === undefined;
  const normalizedRequest = isFetchRequest ? request : adaptNodeRequest(request);
  const result = await handleWritingRequest(normalizedRequest, process.env);
  return sendResponse(result, response);
}

export const maxDuration = 30;
