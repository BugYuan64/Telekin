/**
 * 邮箱账号注册/登录与设备解绑 HTTP REST 客户端模块。
 *
 * 职责：
 * - 封装 `/api/auth/register/code`、`/api/auth/register`、`/api/auth/login`、`/api/auth/me`、`/api/auth/logout` 及
 *   `DELETE /api/devices/:host_id` 请求；
 * - 为全部请求附加可控超时，避免移动端弱网或不可达地址导致界面无限卡在「提交中…」；
 * - 将服务端标准 `ErrorCode` 统一映射为可读异常，供前端页面一致提示。
 */

import { COPY } from '../copy/zhCN';
import type { AuthSession, ClientDeviceInfo, ErrorCode, UserProfile } from '../protocol/messages';

/** 认证与设备管理 REST 请求默认超时（毫秒）。 */
export const AUTH_REQUEST_TIMEOUT_MS = 12_000;

/** 携带协议错误码的认证请求异常，供表单显示可读消息。 */
export class AuthApiError extends Error {
  public readonly code: ErrorCode | 'network';

  constructor(code: ErrorCode | 'network', message: string) {
    super(message);
    this.code = code;
  }
}

/** 优先翻译已知错误码，响应缺少协议错误时以 HTTP 状态构建异常。 */
async function parseError(res: Response): Promise<AuthApiError> {
  try {
    const body = (await res.json()) as { code?: ErrorCode; message?: string };
    if (body?.code) {
      return new AuthApiError(body.code, COPY.errors[body.code] ?? body.message ?? res.statusText);
    }
  } catch {
    // 忽略非 JSON 错误响应
  }
  return new AuthApiError('internal_error', COPY.network.requestFailedWithStatus(res.status));
}

/** 使用 AbortController 发起带超时的 JSON 请求，避免 WebView 弱网或死链无限挂起。 */
async function fetchJsonWithTimeout<T>(
  baseUrl: string,
  path: string,
  init: RequestInit,
  timeoutMs = AUTH_REQUEST_TIMEOUT_MS,
): Promise<T> {
  const controller = new AbortController();
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, timeoutMs);

  try {
    let res: Response;
    try {
      res = await fetch(`${baseUrl}${path}`, {
        ...init,
        signal: controller.signal,
      });
    } catch {
      if (timedOut) {
        const secs = Math.max(1, Math.round(timeoutMs / 1000));
        throw new AuthApiError('network', COPY.auth.timeoutErrorWithHost(baseUrl, secs));
      }
      throw new AuthApiError('network', COPY.auth.networkErrorWithHost(baseUrl));
    }

    if (!res.ok) {
      throw await parseError(res);
    }

    try {
      return (await res.json()) as T;
    } catch {
      if (timedOut) {
        const secs = Math.max(1, Math.round(timeoutMs / 1000));
        throw new AuthApiError('network', COPY.auth.timeoutErrorWithHost(baseUrl, secs));
      }
      throw new AuthApiError('internal_error', COPY.network.requestFailedWithStatus(res.status));
    }
  } finally {
    clearTimeout(timer);
  }
}

/** 向服务端申请发送 6 位注册邮箱验证码。 */
export async function requestRegisterCode(
  baseUrl: string,
  email: string,
  timeoutMs = AUTH_REQUEST_TIMEOUT_MS,
): Promise<{ cooldownSecs: number; expiresInSecs: number }> {
  const data = await fetchJsonWithTimeout<{ cooldown_secs: number; expires_in_secs: number }>(
    baseUrl,
    '/api/auth/register/code',
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ email: email.trim() }),
    },
    timeoutMs,
  );
  return { cooldownSecs: data.cooldown_secs, expiresInSecs: data.expires_in_secs };
}

/** 使用邮箱验证码和密码注册新账号并返回登录会话，网络超时或 HTTP 失败时抛出异常。 */
export async function registerAccount(
  baseUrl: string,
  payload: { email: string; password: string; displayName?: string; code?: string; device?: ClientDeviceInfo },
  timeoutMs = AUTH_REQUEST_TIMEOUT_MS,
): Promise<AuthSession> {
  const data = await fetchJsonWithTimeout<{ access_token: string; user: UserProfile }>(
    baseUrl,
    '/api/auth/register',
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        email: payload.email.trim(),
        password: payload.password,
        display_name: payload.displayName?.trim() || undefined,
        code: payload.code?.trim() || undefined,
        device: payload.device,
      }),
    },
    timeoutMs,
  );
  return { accessToken: data.access_token, user: data.user };
}

/** 使用邮箱和密码登录已有账号并返回会话令牌，网络超时或 HTTP 失败时抛出异常。 */
export async function loginAccount(
  baseUrl: string,
  payload: { email: string; password: string; clientLabel?: string; device?: ClientDeviceInfo },
  timeoutMs = AUTH_REQUEST_TIMEOUT_MS,
): Promise<AuthSession> {
  const data = await fetchJsonWithTimeout<{ access_token: string; user: UserProfile }>(
    baseUrl,
    '/api/auth/login',
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        email: payload.email.trim(),
        password: payload.password,
        client_label: payload.clientLabel,
        device: payload.device,
      }),
    },
    timeoutMs,
  );
  return { accessToken: data.access_token, user: data.user };
}

/** 校验令牌并返回最新用户资料，请求失败时抛出异常。 */
export async function fetchCurrentUser(
  baseUrl: string,
  token: string,
  timeoutMs = AUTH_REQUEST_TIMEOUT_MS,
): Promise<UserProfile> {
  const data = await fetchJsonWithTimeout<{ user: UserProfile }>(
    baseUrl,
    '/api/auth/me',
    {
      headers: { Authorization: `Bearer ${token}` },
    },
    timeoutMs,
  );
  return data.user;
}

/** 尝试吊销当前令牌，网络中断或超时时由调用方继续本地注销。 */
export async function logoutAccount(
  baseUrl: string,
  token: string,
  timeoutMs = 5_000,
): Promise<void> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    await fetch(`${baseUrl}/api/auth/logout`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${token}` },
      signal: controller.signal,
    });
  } catch {
    // 网络断开时仍允许本地清理登录态
  } finally {
    clearTimeout(timer);
  }
}

/** 按设备 ID 解绑当前账号的设备，请求失败时抛出异常。 */
export async function unbindDevice(
  baseUrl: string,
  token: string,
  hostId: string,
  timeoutMs = AUTH_REQUEST_TIMEOUT_MS,
): Promise<void> {
  await fetchJsonWithTimeout<{ ok: boolean }>(
    baseUrl,
    `/api/devices/${encodeURIComponent(hostId)}`,
    {
      method: 'DELETE',
      headers: { Authorization: `Bearer ${token}` },
    },
    timeoutMs,
  );
}

/** 向服务端申请发送 6 位密码重置邮箱验证码。 */
export async function requestPasswordReset(
  baseUrl: string,
  email: string,
  timeoutMs = 18_000,
): Promise<{ cooldownSecs: number; expiresInSecs: number }> {
  const data = await fetchJsonWithTimeout<{
    ok: boolean;
    cooldown_secs: number;
    expires_in_secs: number;
  }>(
    baseUrl,
    '/api/auth/password-reset/request',
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ email: email.trim() }),
    },
    timeoutMs,
  );
  return {
    cooldownSecs: data.cooldown_secs,
    expiresInSecs: data.expires_in_secs,
  };
}

/** 提交 6 位邮箱验证码与新密码完成账号密码重置。 */
export async function confirmPasswordReset(
  baseUrl: string,
  payload: { email: string; code: string; newPassword: string },
  timeoutMs = AUTH_REQUEST_TIMEOUT_MS,
): Promise<void> {
  await fetchJsonWithTimeout<{ ok: boolean }>(
    baseUrl,
    '/api/auth/password-reset/confirm',
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        email: payload.email.trim(),
        code: payload.code.trim(),
        new_password: payload.newPassword,
      }),
    },
    timeoutMs,
  );
}
