/**
 * 邮箱账号登录、注册与邮箱验证码找回密码界面组件（Studio 精修版）。
 *
 * 职责：
 * - 提供邮箱登录、邮箱注册与找回密码三模式表单、密码显隐切换与基础格式校验；
 * - 默认直连内置信令服务器，支持亮/暗主题平滑切换（自定义信令服务器统一在设置页修改）；
 * - 登录或注册成功后将有效会话回调给根应用并自动拉起同账号设备列表。
 */

import React, { useEffect, useState } from 'react';
import { ArrowLeft, Eye, EyeOff, KeyRound, LogIn, Mail, Monitor, Moon, Sun, UserPlus } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import { resolveApiBaseUrl, type AuthSession } from '../../protocol/messages';
import {
  AuthApiError,
  confirmPasswordReset,
  loginAccount,
  registerAccount,
  requestPasswordReset,
} from '../../rtc/authApi';
import type { ThemeMode } from '../../theme/themeStore';

interface AuthViewProps {
  signalingUrl: string;
  isCustomSignalingUrl?: boolean;
  clientName: string;
  themeMode: ThemeMode;
  noticeMessage?: string | null;
  onResetSignalingUrl?: () => void;
  onToggleThemeMode: () => void;
  onAuthenticated: (session: AuthSession) => void;
}

type AuthMode = 'login' | 'register' | 'reset';

/** 呈现账号认证与找回密码表单，将成功的登录会话交给父组件。 */
export const AuthView: React.FC<AuthViewProps> = ({
  signalingUrl,
  isCustomSignalingUrl = false,
  clientName,
  themeMode,
  noticeMessage,
  onResetSignalingUrl,
  onToggleThemeMode,
  onAuthenticated,
}) => {
  const [mode, setMode] = useState<AuthMode>('login');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [resetCode, setResetCode] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [displayName, setDisplayName] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const [sendingCode, setSendingCode] = useState(false);
  const [cooldownSecs, setCooldownSecs] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [successMessage, setSuccessMessage] = useState<string | null>(null);
  const [networkFailure, setNetworkFailure] = useState(false);

  useEffect(() => {
    if (cooldownSecs <= 0) return undefined;
    const timer = window.setInterval(() => {
      setCooldownSecs((prev) => (prev <= 1 ? 0 : prev - 1));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [cooldownSecs]);

  const switchMode = (nextMode: AuthMode) => {
    setMode(nextMode);
    setError(null);
    setNetworkFailure(false);
    if (nextMode !== 'login') {
      setSuccessMessage(null);
    }
    if (nextMode === 'reset') {
      setPassword('');
      setConfirmPassword('');
      setResetCode('');
    }
  };

  /** 发送 6 位邮箱重置验证码并启动冷却倒计时。 */
  const handleSendResetCode = async () => {
    const cleanEmail = email.trim();
    if (!cleanEmail.includes('@')) {
      setNetworkFailure(false);
      setSuccessMessage(null);
      setError(COPY.auth.resetEmailRequired);
      return;
    }
    setError(null);
    setSuccessMessage(null);
    setNetworkFailure(false);
    setSendingCode(true);
    try {
      const apiBase = resolveApiBaseUrl(signalingUrl);
      const res = await requestPasswordReset(apiBase, cleanEmail);
      const mins = Math.max(1, Math.round(res.expiresInSecs / 60));
      setCooldownSecs(Math.max(1, res.cooldownSecs));
      setSuccessMessage(COPY.auth.resetCodeSentNotice(mins));
    } catch (err) {
      if (err instanceof AuthApiError) {
        setNetworkFailure(err.code === 'network');
        setError(err.message);
      } else {
        setNetworkFailure(true);
        setError(COPY.auth.networkError);
      }
    } finally {
      setSendingCode(false);
    }
  };

  /** 校验表单并调用登录、注册或密码重置接口，分别提示业务错误与网络异常。 */
  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const cleanEmail = email.trim();

    if (mode === 'reset') {
      const cleanCode = resetCode.trim();
      if (!cleanEmail.includes('@')) {
        setNetworkFailure(false);
        setError(COPY.auth.resetEmailRequired);
        return;
      }
      if (!/^\d{6}$/.test(cleanCode)) {
        setNetworkFailure(false);
        setError(COPY.auth.resetCodeRequired);
        return;
      }
      if (password.length < 8) {
        setNetworkFailure(false);
        setError(COPY.auth.invalidEmailOrPass);
        return;
      }
      if (password !== confirmPassword) {
        setNetworkFailure(false);
        setError(COPY.auth.resetPasswordMismatch);
        return;
      }
      setError(null);
      setSuccessMessage(null);
      setNetworkFailure(false);
      setSubmitting(true);
      try {
        const apiBase = resolveApiBaseUrl(signalingUrl);
        await confirmPasswordReset(apiBase, {
          email: cleanEmail,
          code: cleanCode,
          newPassword: password,
        });
        setPassword('');
        setConfirmPassword('');
        setResetCode('');
        setCooldownSecs(0);
        setMode('login');
        setSuccessMessage(COPY.auth.resetSuccessNotice);
      } catch (err) {
        if (err instanceof AuthApiError) {
          setNetworkFailure(err.code === 'network');
          setError(err.message);
        } else {
          setNetworkFailure(true);
          setError(COPY.auth.networkError);
        }
      } finally {
        setSubmitting(false);
      }
      return;
    }

    if (!cleanEmail.includes('@') || password.length < 8) {
      setNetworkFailure(false);
      setError(COPY.auth.invalidEmailOrPass);
      return;
    }
    setError(null);
    setSuccessMessage(null);
    setNetworkFailure(false);
    setSubmitting(true);
    try {
      const apiBase = resolveApiBaseUrl(signalingUrl);
      const session =
        mode === 'register'
          ? await registerAccount(apiBase, {
              email: cleanEmail,
              password,
              displayName,
            })
          : await loginAccount(apiBase, {
              email: cleanEmail,
              password,
              clientLabel: clientName,
            });
      onAuthenticated(session);
    } catch (err) {
      if (err instanceof AuthApiError) {
        setNetworkFailure(err.code === 'network');
        setError(err.message);
      } else {
        setNetworkFailure(true);
        setError(COPY.auth.networkError);
      }
    } finally {
      setSubmitting(false);
    }
  };

  const themeLabel =
    themeMode === 'dark' ? COPY.nav.quickThemeToLight : COPY.nav.quickThemeToDark;

  const alertText = error || successMessage || noticeMessage;
  const alertTone = error ? 'danger' : successMessage ? 'ok' : 'warn';

  return (
    <div className="auth-stage">
      <div className="surface-card auth-card">
        <div className="auth-card-top">
          <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
            <div className="sidebar-brand-mark" aria-hidden="true">
              <Monitor size={20} />
            </div>
            <div>
              <div className="sidebar-brand-name">{COPY.brand.name}</div>
              <div className="sidebar-brand-sub">{COPY.brand.subtitle}</div>
            </div>
          </div>
          <button
            type="button"
            className="btn btn-icon"
            onClick={onToggleThemeMode}
            aria-label={themeLabel}
            title={themeLabel}
            data-testid="auth-theme-toggle"
          >
            {themeMode === 'dark' ? <Sun size={17} /> : <Moon size={17} />}
          </button>
        </div>

        {mode !== 'reset' && (
          <div className="segmented" role="tablist" style={{ width: '100%', marginBottom: 20 }}>
            <button
              type="button"
              role="tab"
              aria-selected={mode === 'login'}
              className="segmented-btn"
              style={{ flex: 1 }}
              data-selected={mode === 'login' ? 'true' : 'false'}
              onClick={() => switchMode('login')}
              data-testid="auth-tab-login"
            >
              {COPY.auth.loginTab}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={mode === 'register'}
              className="segmented-btn"
              style={{ flex: 1 }}
              data-selected={mode === 'register' ? 'true' : 'false'}
              onClick={() => switchMode('register')}
              data-testid="auth-tab-register"
            >
              {COPY.auth.registerTab}
            </button>
          </div>
        )}

        <h1 className="page-title" style={{ fontSize: 20, marginBottom: 6 }}>
          {mode === 'login'
            ? COPY.auth.loginTitle
            : mode === 'register'
              ? COPY.auth.registerTitle
              : COPY.auth.resetTitle}
        </h1>
        <p className="card-subtitle" style={{ marginBottom: 18 }}>
          {mode === 'login'
            ? COPY.auth.loginDesc
            : mode === 'register'
              ? COPY.auth.registerDesc
              : COPY.auth.resetDesc}
        </p>

        {alertText && (
          <div
            className="alert-banner"
            data-tone={alertTone}
            style={{ marginBottom: 16 }}
            data-testid="auth-alert"
          >
            <span>{alertText}</span>
            {error && networkFailure && isCustomSignalingUrl && onResetSignalingUrl && (
              <button
                type="button"
                className="btn btn-sm"
                style={{ marginLeft: 'auto', flexShrink: 0 }}
                onClick={() => {
                  onResetSignalingUrl();
                  setError(null);
                  setNetworkFailure(false);
                }}
              >
                {COPY.auth.resetDefaultServer}
              </button>
            )}
          </div>
        )}

        <form className="form-stack" onSubmit={handleSubmit} noValidate>
          <div>
            <label className="field-label" htmlFor="auth-email">
              {COPY.auth.emailLabel}
            </label>
            <input
              id="auth-email"
              type="email"
              className="input"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              placeholder={COPY.auth.emailPlaceholder}
              autoComplete="email"
              required
              data-testid="auth-email-input"
            />
          </div>

          {mode === 'reset' && (
            <div className="view-enter">
              <label className="field-label" htmlFor="auth-reset-code">
                {COPY.auth.resetCodeLabel}
              </label>
              <div style={{ display: 'flex', gap: 8 }}>
                <input
                  id="auth-reset-code"
                  type="text"
                  inputMode="numeric"
                  maxLength={6}
                  className="input mono"
                  style={{ flex: 1 }}
                  value={resetCode}
                  onChange={(e) => setResetCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
                  placeholder={COPY.auth.resetCodePlaceholder}
                  autoComplete="one-time-code"
                  data-testid="auth-reset-code-input"
                />
                <button
                  type="button"
                  className="btn"
                  style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
                  disabled={sendingCode || cooldownSecs > 0}
                  onClick={handleSendResetCode}
                  data-testid="auth-send-code-btn"
                >
                  <Mail size={15} />
                  <span>
                    {sendingCode
                      ? COPY.auth.sendingResetCode
                      : cooldownSecs > 0
                        ? COPY.auth.resendCodeCountdown(cooldownSecs)
                        : COPY.auth.sendResetCode}
                  </span>
                </button>
              </div>
            </div>
          )}

          <div>
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: 6 }}>
              <label className="field-label" htmlFor="auth-password" style={{ marginBottom: 0 }}>
                {mode === 'reset' ? COPY.auth.newPasswordLabel : COPY.auth.passwordLabel}
              </label>
              {mode === 'login' && (
                <button
                  type="button"
                  className="btn btn-sm btn-ghost"
                  style={{ padding: '2px 4px', height: 'auto', fontSize: 12 }}
                  onClick={() => switchMode('reset')}
                  data-testid="auth-forgot-password-btn"
                >
                  {COPY.auth.forgotPasswordLink}
                </button>
              )}
            </div>
            <div className="input-with-action">
              <input
                id="auth-password"
                type={showPassword ? 'text' : 'password'}
                className="input"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder={mode === 'reset' ? COPY.auth.newPasswordPlaceholder : COPY.auth.passwordPlaceholder}
                autoComplete={mode === 'login' ? 'current-password' : 'new-password'}
                minLength={8}
                required
                data-testid="auth-password-input"
              />
              <button
                type="button"
                className="input-inline-action"
                onClick={() => setShowPassword((v) => !v)}
                aria-label={showPassword ? COPY.auth.hidePassword : COPY.auth.showPassword}
                tabIndex={-1}
              >
                {showPassword ? <EyeOff size={15} /> : <Eye size={15} />}
              </button>
            </div>
          </div>

          {mode === 'reset' && (
            <div className="view-enter">
              <label className="field-label" htmlFor="auth-confirm-password">
                {COPY.auth.confirmPasswordLabel}
              </label>
              <input
                id="auth-confirm-password"
                type={showPassword ? 'text' : 'password'}
                className="input"
                value={confirmPassword}
                onChange={(e) => setConfirmPassword(e.target.value)}
                placeholder={COPY.auth.confirmPasswordPlaceholder}
                autoComplete="new-password"
                minLength={8}
                required
                data-testid="auth-confirm-password-input"
              />
            </div>
          )}

          {mode === 'register' && (
            <div className="view-enter">
              <label className="field-label" htmlFor="auth-display-name">
                {COPY.auth.displayNameLabel}
              </label>
              <input
                id="auth-display-name"
                type="text"
                className="input"
                value={displayName}
                onChange={(e) => setDisplayName(e.target.value)}
                placeholder={COPY.auth.displayNamePlaceholder}
                data-testid="auth-name-input"
              />
            </div>
          )}

          <button
            type="submit"
            className="btn btn-primary"
            style={{ height: 42, marginTop: 4 }}
            disabled={submitting}
            data-testid="auth-submit-btn"
          >
            {mode === 'login' ? (
              <LogIn size={16} />
            ) : mode === 'register' ? (
              <UserPlus size={16} />
            ) : (
              <KeyRound size={16} />
            )}
            <span>
              {submitting
                ? mode === 'reset'
                  ? COPY.auth.resetting
                  : COPY.auth.submitting
                : mode === 'login'
                  ? COPY.auth.submitLogin
                  : mode === 'register'
                    ? COPY.auth.submitRegister
                    : COPY.auth.submitReset}
            </span>
          </button>

          {mode === 'reset' && (
            <button
              type="button"
              className="btn btn-ghost"
              style={{ height: 36 }}
              onClick={() => switchMode('login')}
              data-testid="auth-back-login-btn"
            >
              <ArrowLeft size={15} />
              <span>{COPY.auth.backToLoginLink}</span>
            </button>
          )}
        </form>
      </div>
    </div>
  );
};
