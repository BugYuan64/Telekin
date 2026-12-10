/**
 * 邮箱账号登录与注册界面组件（Studio 精修版）。
 *
 * 职责：
 * - 提供邮箱登录与邮箱注册双模式表单、密码显隐切换与基础格式校验；
 * - 支持在登录前配置自定义信令服务器地址，原生端首次启动时直接显示，并集成亮/暗主题平滑切换；
 * - 登录或注册成功后将有效会话回调给根应用并自动拉起同账号设备列表。
 */

import React, { useState } from 'react';
import { ChevronDown, ChevronUp, Eye, EyeOff, LogIn, Monitor, Moon, Sun, UserPlus } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import { isValidSignalingWsUrl, resolveApiBaseUrl, type AuthSession } from '../../protocol/messages';
import { AuthApiError, loginAccount, registerAccount } from '../../rtc/authApi';
import type { ThemeMode } from '../../theme/themeStore';

interface AuthViewProps {
  signalingUrl: string;
  isNativeApp?: boolean;
  clientName: string;
  themeMode: ThemeMode;
  noticeMessage?: string | null;
  onUpdateSignalingUrl: (nextUrl: string) => void;
  onToggleThemeMode: () => void;
  onAuthenticated: (session: AuthSession) => void;
}

/** 呈现账号认证表单与连接选项，将成功的登录会话交给父组件。 */
export const AuthView: React.FC<AuthViewProps> = ({
  signalingUrl,
  isNativeApp = false,
  clientName,
  themeMode,
  noticeMessage,
  onUpdateSignalingUrl,
  onToggleThemeMode,
  onAuthenticated,
}) => {
  const [mode, setMode] = useState<'login' | 'register'>('login');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [displayName, setDisplayName] = useState('');
  const trimmedWs = signalingUrl.trim();
  const needsServer = isNativeApp && !isValidSignalingWsUrl(trimmedWs);
  const [showAdvanced, setShowAdvanced] = useState(needsServer);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  /** 校验表单并调用对应认证接口，分别提示接口错误与网络异常。 */
  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (needsServer) {
      setShowAdvanced(true);
      setError(COPY.auth.appServerUrlRequired);
      return;
    }
    const cleanEmail = email.trim();
    if (!cleanEmail.includes('@') || password.length < 8) {
      setError(COPY.auth.invalidEmailOrPass);
      return;
    }
    setError(null);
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
        setError(err.message);
      } else {
        setError(COPY.auth.networkError);
      }
    } finally {
      setSubmitting(false);
    }
  };

  const themeLabel =
    themeMode === 'dark' ? COPY.nav.quickThemeToLight : COPY.nav.quickThemeToDark;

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

        <div className="segmented" role="tablist" style={{ width: '100%', marginBottom: 20 }}>
          <button
            type="button"
            role="tab"
            aria-selected={mode === 'login'}
            className="segmented-btn"
            style={{ flex: 1 }}
            data-selected={mode === 'login' ? 'true' : 'false'}
            onClick={() => {
              setMode('login');
              setError(null);
            }}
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
            onClick={() => {
              setMode('register');
              setError(null);
            }}
            data-testid="auth-tab-register"
          >
            {COPY.auth.registerTab}
          </button>
        </div>

        <h1 className="page-title" style={{ fontSize: 20, marginBottom: 6 }}>
          {mode === 'login' ? COPY.auth.loginTitle : COPY.auth.registerTitle}
        </h1>
        <p className="card-subtitle" style={{ marginBottom: 18 }}>
          {mode === 'login' ? COPY.auth.loginDesc : COPY.auth.registerDesc}
        </p>

        {(error || noticeMessage) && (
          <div
            className="alert-banner"
            data-tone={error ? 'danger' : 'warn'}
            style={{ marginBottom: 16 }}
            data-testid="auth-alert"
          >
            <span>{error || noticeMessage}</span>
          </div>
        )}

        <form className="form-stack" onSubmit={handleSubmit}>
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

          <div>
            <label className="field-label" htmlFor="auth-password">
              {COPY.auth.passwordLabel}
            </label>
            <div className="input-with-action">
              <input
                id="auth-password"
                type={showPassword ? 'text' : 'password'}
                className="input"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder={COPY.auth.passwordPlaceholder}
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

          <div>
            <button
              type="button"
              className="btn btn-sm btn-ghost"
              style={{ paddingLeft: 4 }}
              onClick={() => setShowAdvanced((v) => !v)}
              aria-expanded={showAdvanced}
            >
              {showAdvanced ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
              <span>{COPY.auth.serverHintToggle}</span>
            </button>
            {showAdvanced && (
              <div className="view-enter" style={{ marginTop: 8 }}>
                <label className="field-label" htmlFor="auth-server-url">
                  {COPY.auth.serverUrlLabel}
                </label>
                <input
                  id="auth-server-url"
                  className="input mono"
                  value={signalingUrl}
                  onChange={(e) => onUpdateSignalingUrl(e.target.value)}
                  placeholder={isNativeApp ? COPY.auth.appServerUrlPlaceholder : COPY.auth.serverUrlPlaceholder}
                  aria-describedby={needsServer ? 'auth-server-hint' : undefined}
                />
                {needsServer && (
                  <p id="auth-server-hint" className="field-hint">{COPY.auth.appServerUrlRequired}</p>
                )}
              </div>
            )}
          </div>

          <button
            type="submit"
            className="btn btn-primary"
            style={{ height: 42, marginTop: 4 }}
            disabled={submitting}
            data-testid="auth-submit-btn"
          >
            {mode === 'login' ? <LogIn size={16} /> : <UserPlus size={16} />}
            <span>
              {submitting
                ? COPY.auth.submitting
                : mode === 'login'
                  ? COPY.auth.submitLogin
                  : COPY.auth.submitRegister}
            </span>
          </button>
        </form>
      </div>
    </div>
  );
};
