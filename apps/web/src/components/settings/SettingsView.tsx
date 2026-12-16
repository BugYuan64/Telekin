/**
 * 连接参数、ICE (STUN/TURN) 节点与双主题语义令牌设置视图。
 *
 * 职责：
 * - 编辑并保存信令地址、默认控制端名称及默认视频帧率/码率/分辨率上限；
 * - 管理自定义 STUN/TURN 穿透中继服务器列表；
 * - 独立编辑浅色/深色两套语义配色令牌：改当前主题立即全局联动生效，
 *   改非当前主题仅持久化不隐式切换，重置仅恢复所选主题默认值。
 */

import React, { useEffect, useState } from 'react';
import { Plus, RotateCcw, Save, Trash2 } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import {
  DEFAULT_SIGNALING_WS_URL,
  QUALITY_BITRATE_SPEC,
  QUALITY_FPS_SPEC,
  STREAM_CONFIG_SCHEMA_VERSION,
  effectiveBitrateFor,
  getQualityTierSpec,
  isValidSignalingWsUrl,
  type ClientSettings,
  type IceServerConfig,
  type QualityTier,
} from '../../protocol/messages';
import { QUALITY_TIERS, formatBitrateMbps } from '../remote/RemoteInputMath';
import {
  THEME_TOKEN_KEYS,
  type PersistedThemeState,
  type ThemeMode,
  type ThemeTokenKey,
} from '../../theme/themeStore';

interface SettingsViewProps {
  settings: ClientSettings;
  onSaveSettings: (next: ClientSettings) => void;
  themeState: PersistedThemeState;
  onSwitchActiveTheme: (mode: ThemeMode) => void;
  onUpdateThemeToken: (targetMode: ThemeMode, key: ThemeTokenKey, value: string) => void;
  onResetTheme: (targetMode: ThemeMode) => void;
}

interface TokenHexInputProps {
  tokenKey: ThemeTokenKey;
  value: string;
  onCommit: (value: string) => void;
}

/** 保留逐字符编辑的草稿，完整色值即时提交，离开输入框时恢复未完成的草稿。 */
function TokenHexInput({ tokenKey, value, onCommit }: TokenHexInputProps) {
  const [draft, setDraft] = useState(value);

  useEffect(() => {
    setDraft(value);
  }, [value]);

  /** 仅提交完整的六位十六进制色值，输入框仍保留用户输入。 */
  const handleChange = (event: React.ChangeEvent<HTMLInputElement>) => {
    const raw = event.target.value;
    setDraft(raw);
    if (/^#[0-9a-fA-F]{6}$/.test(raw)) {
      onCommit(raw.toLowerCase());
    }
  };

  /** 失焦或按 Enter 时还原为已提交的规范色值。 */
  const restoreValue = () => setDraft(value);

  return (
    <input
      type="text"
      className="token-hex-input"
      value={draft}
      aria-label={`${COPY.settings.tokens[tokenKey]} ${COPY.settings.tokenHexSuffix}`}
      onChange={handleChange}
      onBlur={restoreValue}
      onKeyDown={(event) => {
        if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
          event.preventDefault();
          restoreValue();
        }
      }}
      data-testid={`token-hex-${tokenKey}`}
    />
  );
}

/** 展示连接、ICE 和双主题设置，通过父级回调应用并保存配置。 */
export const SettingsView: React.FC<SettingsViewProps> = ({
  settings,
  onSaveSettings,
  themeState,
  onSwitchActiveTheme,
  onUpdateThemeToken,
  onResetTheme,
}) => {
  const [draft, setDraft] = useState<ClientSettings>(settings);
  const [savedNotice, setSavedNotice] = useState(false);
  const [connectionError, setConnectionError] = useState<string | null>(null);

  // ICE 节点新增表单
  const [newIceUrl, setNewIceUrl] = useState('');
  const [newIceUser, setNewIceUser] = useState('');
  const [newIceCred, setNewIceCred] = useState('');

  // 允许用户独立选择“正在编辑哪一套主题”，不会自动切换当前激活主题
  const [editingMode, setEditingMode] = useState<ThemeMode>(themeState.mode);

  useEffect(() => {
    setDraft(settings);
  }, [settings]);

  /** 校验并提交当前连接配置，短暂显示保存提示。 */
  const handleSaveConnection = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmedUrl = draft.signalingUrl.trim();
    if (trimmedUrl && !isValidSignalingWsUrl(trimmedUrl)) {
      setConnectionError(COPY.settings.signalingUrlInvalid);
      return;
    }
    setConnectionError(null);
    const next: ClientSettings = {
      ...draft,
      signalingUrl: trimmedUrl,
      streamConfigVersion: STREAM_CONFIG_SCHEMA_VERSION,
      streamConfigMigrationNotice: null,
    };
    setDraft(next);
    onSaveSettings(next);
    setSavedNotice(true);
    window.setTimeout(() => setSavedNotice(false), 2000);
  };

  const handleDismissMigrationNotice = () => {
    const next: ClientSettings = { ...draft, streamConfigMigrationNotice: null };
    setDraft(next);
    onSaveSettings(next);
  };

  const handleSelectDefaultTier = (tier: QualityTier) => {
    const spec = getQualityTierSpec(tier);
    const nextBitrate = effectiveBitrateFor(tier, draft.defaultFps, draft.customBitrateKbps);
    setDraft({
      ...draft,
      streamConfigCustomized: true,
      defaultQualityTier: tier,
      defaultMaxWidth: spec.maxWidth,
      defaultBitrateKbps: nextBitrate,
    });
  };

  const handleChangeDefaultFps = (nextFpsRaw: number) => {
    const maxFps = draft.allowHighFps ? QUALITY_FPS_SPEC.high_fps_max : QUALITY_FPS_SPEC.max;
    const nextFps = Math.min(maxFps, Math.max(QUALITY_FPS_SPEC.min, Math.round(nextFpsRaw)));
    const nextBitrate = effectiveBitrateFor(draft.defaultQualityTier, nextFps, draft.customBitrateKbps);
    setDraft({
      ...draft,
      streamConfigCustomized: true,
      defaultFps: nextFps,
      defaultBitrateKbps: nextBitrate,
    });
  };

  const handleToggleAllowHighFps = (enabled: boolean) => {
    const nextFps = !enabled && draft.defaultFps > QUALITY_FPS_SPEC.max ? QUALITY_FPS_SPEC.max : draft.defaultFps;
    const nextBitrate = effectiveBitrateFor(draft.defaultQualityTier, nextFps, draft.customBitrateKbps);
    setDraft({
      ...draft,
      streamConfigCustomized: true,
      allowHighFps: enabled,
      defaultFps: nextFps,
      defaultBitrateKbps: nextBitrate,
    });
  };

  const handleToggleManualBitrate = (enabled: boolean) => {
    const nextCustom = enabled
      ? effectiveBitrateFor(draft.defaultQualityTier, draft.defaultFps, draft.defaultBitrateKbps)
      : null;
    const nextBitrate = effectiveBitrateFor(draft.defaultQualityTier, draft.defaultFps, nextCustom);
    setDraft({
      ...draft,
      streamConfigCustomized: true,
      customBitrateKbps: nextCustom,
      defaultBitrateKbps: nextBitrate,
    });
  };

  /** 忽略空地址，保存新增 ICE 节点并清空新增表单。 */
  const handleAddIceServer = () => {
    const url = newIceUrl.trim();
    if (!url) return;
    const entry: IceServerConfig = {
      urls: [url],
      ...(newIceUser.trim() ? { username: newIceUser.trim() } : {}),
      ...(newIceCred.trim() ? { credential: newIceCred.trim() } : {}),
    };
    const next: ClientSettings = {
      ...draft,
      customIceServers: [...draft.customIceServers, entry],
    };
    setDraft(next);
    onSaveSettings(next);
    setNewIceUrl('');
    setNewIceUser('');
    setNewIceCred('');
  };

  /** 按列表位置移除节点并立即保存。 */
  const handleRemoveIceServer = (index: number) => {
    const next: ClientSettings = {
      ...draft,
      customIceServers: draft.customIceServers.filter((_, idx) => idx !== index),
    };
    setDraft(next);
    onSaveSettings(next);
  };

  /** 清空已配置的 ICE 节点并保存当前连接草稿。 */
  const handleResetIceServers = () => {
    const next = { ...draft, customIceServers: [] };
    setDraft(next);
    onSaveSettings(next);
  };

  const editingTokens = themeState.themes[editingMode];
  const isEditingInactive = editingMode !== themeState.mode;
  const settingsFpsMax = draft.allowHighFps ? QUALITY_FPS_SPEC.high_fps_max : QUALITY_FPS_SPEC.max;
  const settingsManualBitrate = draft.customBitrateKbps != null;
  const settingsEffectiveBitrate = effectiveBitrateFor(
    draft.defaultQualityTier,
    draft.defaultFps,
    draft.customBitrateKbps,
  );
  const settingsEffectiveMbps = formatBitrateMbps(settingsEffectiveBitrate);
  const activeTierSpec = getQualityTierSpec(draft.defaultQualityTier);

  return (
    <div className="settings-grid view-enter">
      <div className="page-header" style={{ marginBottom: 4 }}>
        <div>
          <h1 className="page-title">{COPY.settings.pageTitle}</h1>
          <p className="page-desc">{COPY.settings.pageDesc}</p>
        </div>
      </div>

      {/* 1. 信令与默认串流参数 */}
      <form className="surface-card form-stack" onSubmit={handleSaveConnection}>
        <div>
          <h2 className="card-title">{COPY.settings.connectionSection}</h2>
        </div>

        {draft.streamConfigMigrationNotice && (
          <div className="alert-banner" data-tone="accent" role="status" data-testid="settings-migration-notice">
            <span>{draft.streamConfigMigrationNotice}</span>
            <button
              type="button"
              className="btn btn-sm"
              data-testid="settings-dismiss-migration-btn"
              onClick={handleDismissMigrationNotice}
            >
              {COPY.remote.dismissNotice}
            </button>
          </div>
        )}

        <div className="form-grid-2">
          <div>
            <label className="field-label" htmlFor="set-signaling-url">
              {COPY.settings.signalingUrlLabel}
            </label>
            <input
              id="set-signaling-url"
              className="input mono"
              value={draft.signalingUrl}
              onChange={(e) => {
                setDraft({ ...draft, signalingUrl: e.target.value });
                if (connectionError) setConnectionError(null);
              }}
              placeholder={DEFAULT_SIGNALING_WS_URL}
            />
            <div className="field-hint">{COPY.settings.signalingUrlHint}</div>
            {connectionError && (
              <div className="alert-banner" data-tone="danger" style={{ marginTop: 8 }}>
                <span>{connectionError}</span>
              </div>
            )}
          </div>

          <div>
            <label className="field-label" htmlFor="set-client-name">
              {COPY.settings.clientNameLabel}
            </label>
            <input
              id="set-client-name"
              className="input"
              value={draft.clientName}
              onChange={(e) => setDraft({ ...draft, clientName: e.target.value })}
            />
          </div>

          <div>
            <span className="field-label">{COPY.settings.defaultQualityTierLabel}</span>
            <div
              className="segmented quality-tier-chips"
              role="group"
              aria-label={COPY.settings.defaultQualityTierLabel}
            >
              {QUALITY_TIERS.map((tier) => (
                <button
                  key={tier.id}
                  type="button"
                  className="segmented-btn"
                  data-selected={draft.defaultQualityTier === tier.id}
                  aria-pressed={draft.defaultQualityTier === tier.id}
                  data-testid={`settings-tier-${tier.id}`}
                  onClick={() => handleSelectDefaultTier(tier.id)}
                >
                  {tier.label}
                </button>
              ))}
            </div>
            <div className="field-hint">{activeTierSpec.description}</div>
          </div>

          <div>
            <div className="quality-slider-header">
              <label className="field-label" htmlFor="set-fps" style={{ marginBottom: 0 }}>
                {COPY.settings.defaultFpsLabel}: <span className="mono">{draft.defaultFps} fps</span>
              </label>
              <span className="field-hint mono" style={{ marginTop: 0 }}>
                {COPY.remote.fpsRangeHint(QUALITY_FPS_SPEC.min, settingsFpsMax)}
              </span>
            </div>
            <input
              id="set-fps"
              type="range"
              min={QUALITY_FPS_SPEC.min}
              max={settingsFpsMax}
              step={QUALITY_FPS_SPEC.step}
              value={Math.min(settingsFpsMax, Math.max(QUALITY_FPS_SPEC.min, draft.defaultFps))}
              data-testid="settings-fps-slider"
              onChange={(e) => handleChangeDefaultFps(Number(e.target.value))}
              style={{ width: '100%' }}
            />
            <div className="quality-bitrate-summary" style={{ marginTop: 6 }} data-testid="settings-effective-bitrate">
              <span className="field-hint mono" style={{ marginTop: 0 }}>
                {settingsManualBitrate
                  ? COPY.remote.effectiveBitrateManual(settingsEffectiveMbps)
                  : COPY.settings.defaultAutoBitrateHint(settingsEffectiveMbps)}
              </span>
              {settingsManualBitrate && (
                <button
                  type="button"
                  className="btn btn-sm"
                  data-testid="settings-restore-auto-bitrate-btn"
                  onClick={() => handleToggleManualBitrate(false)}
                >
                  {COPY.remote.restoreAutoBitrate}
                </button>
              )}
            </div>
          </div>
        </div>

        <details className="quality-disclosure" data-testid="settings-advanced-disclosure">
          <summary className="quality-disclosure-summary">{COPY.remote.advancedQualitySummary}</summary>
          <div className="quality-disclosure-body">
            <label className="input-prefs-toggle">
              <input
                type="checkbox"
                checked={draft.allowHighFps}
                data-testid="settings-allow-high-fps"
                onChange={(e) => handleToggleAllowHighFps(e.currentTarget.checked)}
              />
              <span className="input-prefs-toggle-body">
                <span>{COPY.settings.defaultAllowHighFpsLabel}</span>
                <span className="input-prefs-desc">{COPY.remote.unlockHighFpsDesc}</span>
              </span>
            </label>

            <label className="input-prefs-toggle">
              <input
                type="checkbox"
                checked={settingsManualBitrate}
                data-testid="settings-manual-bitrate-toggle"
                onChange={(e) => handleToggleManualBitrate(e.currentTarget.checked)}
              />
              <span className="input-prefs-toggle-body">
                <span>{COPY.settings.defaultManualBitrateLabel}</span>
                <span className="input-prefs-desc">{COPY.remote.manualBitrateDesc}</span>
              </span>
            </label>

            <div className="form-grid-2">
              <div>
                <label className="field-label" htmlFor="set-bitrate">
                  {COPY.settings.defaultBitrateLabel}
                </label>
                <input
                  id="set-bitrate"
                  type="number"
                  min={QUALITY_BITRATE_SPEC.min_kbps}
                  max={QUALITY_BITRATE_SPEC.max_kbps}
                  step={QUALITY_BITRATE_SPEC.round_step_kbps}
                  disabled={!settingsManualBitrate}
                  className="input mono"
                  value={settingsEffectiveBitrate}
                  onChange={(e) => {
                    const next = Number(e.target.value);
                    if (!Number.isFinite(next)) return;
                    setDraft({
                      ...draft,
                      streamConfigCustomized: true,
                      customBitrateKbps: next,
                      defaultBitrateKbps: next,
                    });
                  }}
                />
              </div>

              <div>
                <label className="field-label" htmlFor="set-max-width">
                  {COPY.settings.defaultMaxWidthLabel}
                </label>
                <input
                  id="set-max-width"
                  type="number"
                  min={0}
                  max={3840}
                  step={160}
                  className="input mono"
                  value={draft.defaultMaxWidth}
                  onChange={(e) => setDraft({
                    ...draft,
                    streamConfigCustomized: true,
                    defaultMaxWidth: Number(e.target.value),
                  })}
                />
              </div>
            </div>
          </div>
        </details>

        <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
          <button type="submit" className="btn btn-primary">
            <Save size={15} />
            <span>{COPY.settings.saveConnection}</span>
          </button>
          {savedNotice && <span className="pill" data-tone="ok">{COPY.settings.savedHint}</span>}
        </div>
      </form>

      {/* 2. 自定义 STUN / TURN 服务器 */}
      <section className="surface-card">
        <h2 className="card-title">{COPY.settings.iceSection}</h2>
        <p className="card-subtitle">{COPY.settings.iceHint}</p>

        {draft.customIceServers.length > 0 && (
          <div className="ice-list">
            {draft.customIceServers.map((srv, idx) => (
              <div key={`${srv.urls[0]}-${idx}`} className="ice-item">
                <div>
                  <div className="mono" style={{ fontSize: 13 }}>
                    {srv.urls.join(', ')}
                  </div>
                  {srv.username && (
                    <div className="field-hint" style={{ marginTop: 2 }}>
                      {COPY.settings.iceUserPrefix}：{srv.username} · {COPY.settings.iceCredentialMask}
                    </div>
                  )}
                </div>
                <button
                  type="button"
                  className="btn btn-sm btn-danger"
                  onClick={() => handleRemoveIceServer(idx)}
                >
                  <Trash2 size={14} />
                  <span>{COPY.settings.removeIceServer}</span>
                </button>
              </div>
            ))}
          </div>
        )}

        <div className="form-grid-2" style={{ marginBottom: 12 }}>
          <input
            className="input mono"
            value={newIceUrl}
            onChange={(e) => setNewIceUrl(e.target.value)}
            placeholder={COPY.settings.iceUrlPlaceholder}
          />
          <input
            className="input"
            value={newIceUser}
            onChange={(e) => setNewIceUser(e.target.value)}
            placeholder={COPY.settings.iceUserPlaceholder}
          />
          <input
            type="password"
            className="input"
            value={newIceCred}
            onChange={(e) => setNewIceCred(e.target.value)}
            placeholder={COPY.settings.iceCredPlaceholder}
          />
          <div style={{ display: 'flex', gap: 8 }}>
            <button type="button" className="btn btn-primary" onClick={handleAddIceServer}>
              <Plus size={15} />
              <span>{COPY.settings.addIceServer}</span>
            </button>
            {draft.customIceServers.length > 0 && (
              <button
                type="button"
                className="btn"
                onClick={handleResetIceServers}
              >
                {COPY.settings.resetIceServers}
              </button>
            )}
          </div>
        </div>
      </section>

      {/* 3. 双主题语义配色令牌定制 */}
      <section className="surface-card">
        <h2 className="card-title">{COPY.settings.themeSection}</h2>
        <p className="card-subtitle">{COPY.settings.themePreviewDesc}</p>

        <div className="theme-controls-bar">
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <span className="field-label" style={{ marginBottom: 0 }}>
              {COPY.settings.activeThemeLabel}
            </span>
            <div className="segmented" role="group" aria-label={COPY.settings.activeThemeLabel}>
              <button
                type="button"
                className="segmented-btn"
                data-selected={themeState.mode === 'light' ? 'true' : 'false'}
                onClick={() => onSwitchActiveTheme('light')}
                data-testid="active-theme-light"
              >
                {COPY.settings.lightMode}
              </button>
              <button
                type="button"
                className="segmented-btn"
                data-selected={themeState.mode === 'dark' ? 'true' : 'false'}
                onClick={() => onSwitchActiveTheme('dark')}
                data-testid="active-theme-dark"
              >
                {COPY.settings.darkMode}
              </button>
            </div>
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
            <span className="field-label" style={{ marginBottom: 0 }}>
              {COPY.settings.editingThemeLabel}
            </span>
            <div className="segmented" role="group" aria-label={COPY.settings.editingThemeLabel}>
              <button
                type="button"
                className="segmented-btn"
                data-selected={editingMode === 'light' ? 'true' : 'false'}
                onClick={() => setEditingMode('light')}
                data-testid="edit-theme-light"
              >
                {COPY.settings.lightMode}
              </button>
              <button
                type="button"
                className="segmented-btn"
                data-selected={editingMode === 'dark' ? 'true' : 'false'}
                onClick={() => setEditingMode('dark')}
                data-testid="edit-theme-dark"
              >
                {COPY.settings.darkMode}
              </button>
            </div>

            <button
              type="button"
              className="btn btn-sm"
              onClick={() => onResetTheme(editingMode)}
              data-testid="reset-editing-theme"
            >
              <RotateCcw size={14} />
              <span>{COPY.settings.resetEditingTheme}</span>
            </button>
          </div>
        </div>

        {isEditingInactive && (
          <div className="alert-banner" data-tone="warn" style={{ marginBottom: 14 }}>
            <span>{COPY.settings.editingInactiveNotice}</span>
          </div>
        )}

        <div className="token-grid">
          {THEME_TOKEN_KEYS.map((key) => {
            const value = editingTokens[key];
            return (
              <div key={key} className="token-row">
                <span className="token-row-label">{COPY.settings.tokens[key]}</span>
                <div className="token-picker-wrap">
                  <input
                    type="color"
                    className="token-color-input"
                    value={value}
                    aria-label={COPY.settings.tokens[key]}
                    onChange={(e) => onUpdateThemeToken(editingMode, key, e.target.value)}
                    data-testid={`token-color-${key}`}
                  />
                  <TokenHexInput
                    key={editingMode}
                    tokenKey={key}
                    value={value}
                    onCommit={(next) => onUpdateThemeToken(editingMode, key, next)}
                  />
                </div>
              </div>
            );
          })}
        </div>

        <div className="theme-preview-box">
          <div>
            <strong>{COPY.settings.themePreviewTitle}</strong>
            <div className="field-hint" style={{ marginTop: 4 }}>
              {COPY.settings.themePreviewDesc}
            </div>
          </div>
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
            <span className="pill" data-tone="accent">
              {COPY.settings.previewAccent}
            </span>
            <span className="pill" data-tone="ok">
              {COPY.settings.previewOnline}
            </span>
            <span className="pill" data-tone="warn">
              {COPY.settings.previewRelay}
            </span>
            <span className="pill" data-tone="danger">
              {COPY.settings.previewDisconnected}
            </span>
          </div>
        </div>
      </section>
    </div>
  );
};
