/**
 * 账号绑定设备目录视图（Studio 精修版 + 严格单设备互斥控制）。
 *
 * 职责：
 * - 顶部简洁 KPI 概览在线数、绑定总数与当前控制状态；
 * - 明确区分 4 种设备状态：本端控制中 / 已被其他控制端占用（锁死禁连）/ 在线可连 / 离线；
 * - 同账号一次仅控一台：本端已控设备 A 时点击空闲设备 B 弹出切换确认；目标正被其他控制端占用时严禁抢占；
 * - 在 Windows 一体端展示本机被控面板，并阻止本机回连；
 * - 将被控端启动命令收纳入按需展开面板，保持主画面干净整洁。
 */

import React, { useEffect, useRef, useState } from 'react';
import {
  Activity,
  ChevronDown,
  ChevronUp,
  Clipboard,
  Copy,
  Laptop,
  Lock,
  Monitor,
  PhoneOff,
  PlugZap,
  Plus,
  RefreshCw,
  Server,
  Terminal,
  Trash2,
  Volume2,
} from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { LocalHostEnvInfo, LocalHostStatusSnapshot } from '../../desktop/tauriBridge';
import { createDefaultLocalHostSettings, type HostSummary, type LocalHostSettings, type UserProfile } from '../../protocol/messages';
import { LocalHostPanel } from './LocalHostPanel';

interface DevicesViewProps {
  user: UserProfile;
  signalingWsUrl: string;
  hosts: HostSummary[];
  selfControllingHostId: string | null;
  accountActiveHostId: string | null;
  pendingSwitchHostId: string | null;
  signalingConnected: boolean;
  isConnecting: boolean;
  errorMessage: string | null;
  onRefresh: () => void;
  onConnect: (hostId: string, forceSwitch?: boolean) => void;
  onCancelSwitch: () => void;
  onEnterSession: () => void;
  onDisconnectActive: () => void;
  onUnbind: (hostId: string) => void;
  canHostDesktop?: boolean;
  localHostEnv?: LocalHostEnvInfo | null;
  localHostStatus?: LocalHostStatusSnapshot | null;
  localHostBusy?: React.ComponentProps<typeof LocalHostPanel>['busy'];
  localHostError?: string | null;
  localHostSettings?: LocalHostSettings;
  onChangeLocalHostSettings?: (settings: LocalHostSettings) => void;
  onToggleMinimizeToTray?: (checked: boolean) => void;
  onStartLocalHost?: () => void;
  onStopLocalHost?: () => void;
  onReprobeLocalHost?: () => void;
}

/** 展示账号设备和独占控制状态，经父级回调连接、切换或解绑设备。 */
export const DevicesView: React.FC<DevicesViewProps> = ({
  user,
  signalingWsUrl,
  hosts,
  selfControllingHostId,
  accountActiveHostId,
  pendingSwitchHostId,
  signalingConnected,
  isConnecting,
  errorMessage,
  onRefresh,
  onConnect,
  onCancelSwitch,
  onEnterSession,
  onDisconnectActive,
  onUnbind,
  canHostDesktop,
  localHostEnv,
  localHostStatus,
  localHostBusy,
  localHostError,
  localHostSettings,
  onChangeLocalHostSettings,
  onToggleMinimizeToTray,
  onStartLocalHost,
  onStopLocalHost,
  onReprobeLocalHost,
}) => {
  const [copyStatus, setCopyStatus] = useState<'copied' | 'failed' | null>(null);
  const copyAttempt = useRef(0);
  const copyFeedbackTimer = useRef<number | null>(null);

  useEffect(() => () => {
    copyAttempt.current += 1;
    if (copyFeedbackTimer.current !== null) window.clearTimeout(copyFeedbackTimer.current);
  }, []);
  const [showBindGuide, setShowBindGuide] = useState(false);

  const onlineCount = hosts.filter((h) => h.online).length;
  const activeHostRecord = hosts.find((h) => h.host_id === accountActiveHostId) ?? null;

  const bindCommand = `telekin-host.exe --signaling-url ${signalingWsUrl} --email ${user.email} --password ${COPY.devices.passwordPlaceholderArg}`;

  /** Reports the latest copy result, including when clipboard access is unavailable. */
  const handleCopyCommand = async () => {
    const attempt = ++copyAttempt.current;
    let status: 'copied' | 'failed' = 'failed';
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(bindCommand);
        status = 'copied';
      }
    } catch {
      // A rejected write leaves the command available for manual copying.
    }
    if (attempt !== copyAttempt.current) return;
    if (copyFeedbackTimer.current !== null) window.clearTimeout(copyFeedbackTimer.current);
    setCopyStatus(status);
    copyFeedbackTimer.current = window.setTimeout(() => {
      setCopyStatus(null);
      copyFeedbackTimer.current = null;
    }, status === 'failed' ? 3000 : 2000);
  };

  const controlSummary = selfControllingHostId
    ? selfControllingHostId
    : accountActiveHostId
      ? `${accountActiveHostId}（${activeHostRecord?.active_client_name ?? COPY.devices.otherClientShort}）`
      : COPY.devices.statIdle;

  return (
    <div className="page-container view-enter">
      <div className="page-header">
        <div>
          <h1 className="page-title">{COPY.devices.pageTitle}</h1>
          <p className="page-desc">{COPY.devices.pageDesc}</p>
        </div>
        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
          <button
            type="button"
            className="btn"
            onClick={() => setShowBindGuide((v) => !v)}
            data-testid="toggle-bind-guide-btn"
          >
            {showBindGuide ? <ChevronUp size={15} /> : <Plus size={15} />}
            <span>
              {showBindGuide
                ? COPY.devices.bindGuideClose
                : canHostDesktop ? COPY.devices.bindGuideOtherToggle : COPY.devices.bindGuideToggle}
            </span>
          </button>
          <button
            type="button"
            className="btn"
            onClick={onRefresh}
            disabled={!signalingConnected}
          >
            <RefreshCw size={15} />
            <span>{COPY.devices.refresh}</span>
          </button>
        </div>
      </div>

      {/* 顶部三项极简核心指标卡 */}
      <div className="kpi-strip">
        <div className="kpi-card">
          <div>
            <div className="kpi-label">{COPY.devices.statOnline}</div>
            <div className="kpi-value mono">{onlineCount}</div>
          </div>
          <div className="kpi-icon">
            <Activity size={18} />
          </div>
        </div>

        <div className="kpi-card">
          <div>
            <div className="kpi-label">{COPY.devices.statBound}</div>
            <div className="kpi-value mono">{hosts.length}</div>
          </div>
          <div className="kpi-icon">
            <Server size={18} />
          </div>
        </div>

        <div className="kpi-card">
          <div style={{ minWidth: 0 }}>
            <div className="kpi-label">{COPY.devices.statControl}</div>
            <div
              className="kpi-value mono"
              style={{
                fontSize: 15,
                overflow: 'hidden',
                textOverflow: 'ellipsis',
                whiteSpace: 'nowrap',
              }}
              title={controlSummary}
            >
              {controlSummary}
            </div>
          </div>
          <div className="kpi-icon">
            {accountActiveHostId && !selfControllingHostId ? (
              <Lock size={18} />
            ) : (
              <Laptop size={18} />
            )}
          </div>
        </div>
      </div>

      {showBindGuide && (
        <section className="surface-card bind-guide-panel">
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 10,
              flexWrap: 'wrap',
              marginBottom: 8,
            }}
          >
            <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
              <Terminal size={16} style={{ color: 'var(--accent-primary)' }} />
              <h2 className="card-title" style={{ margin: 0 }}>
                {COPY.devices.bindGuideTitle}
              </h2>
            </div>
            <div style={{ display: 'flex', gap: 8 }}>
              <button type="button" className="btn btn-sm btn-primary" onClick={handleCopyCommand}>
                <Copy size={13} />
                <span>{copyStatus === 'copied' ? COPY.devices.copiedCommand : COPY.devices.copyCommand}</span>
              </button>
              <button
                type="button"
                className="btn btn-sm btn-ghost"
                onClick={() => setShowBindGuide(false)}
                aria-label={COPY.devices.bindGuideClose}
              >
                <ChevronDown size={14} />
              </button>
            </div>
          </div>
          <p className="card-subtitle" style={{ marginBottom: 10 }}>
            {COPY.devices.bindGuideDesc}
          </p>
          {copyStatus === 'failed' && (
            <div className="alert-banner" data-tone="warn" role="status">
              {COPY.devices.copyCommandFailed}
            </div>
          )}
          <pre className="code-block mono">{bindCommand}</pre>
        </section>
      )}

      {errorMessage && (
        <div
          className="alert-banner"
          data-tone="danger"
          style={{ marginBottom: 16 }}
          data-testid="devices-error-banner"
        >
          <span>{errorMessage}</span>
        </div>
      )}

      {pendingSwitchHostId && (
        <div
          className="alert-banner"
          data-tone="warn"
          style={{ marginBottom: 18, flexWrap: 'wrap' }}
          data-testid="single-control-switch-banner"
        >
          <span>
            <strong>{COPY.devices.singleControlTitle}：</strong>
            {COPY.devices.singleControlSwitchPrefix}{' '}
            <code className="mono">{selfControllingHostId ?? COPY.devices.currentDeviceFallback}</code>
            {COPY.devices.singleControlSwitchMid}{' '}
            <code className="mono">{pendingSwitchHostId}</code>{COPY.devices.singleControlSwitchSuffix}
          </span>
          <div style={{ display: 'flex', gap: 8 }}>
            <button
              type="button"
              className="btn btn-sm btn-primary"
              onClick={() => onConnect(pendingSwitchHostId, true)}
              data-testid="confirm-switch-host-btn"
            >
              {COPY.devices.singleControlConfirm}
            </button>
            <button type="button" className="btn btn-sm" onClick={onCancelSwitch}>
              {COPY.devices.cancelAction}
            </button>
          </div>
        </div>
      )}

      {canHostDesktop && (
        <LocalHostPanel
          env={localHostEnv}
          status={localHostStatus}
          busy={localHostBusy}
          errorMessage={localHostError}
          settings={localHostSettings ?? createDefaultLocalHostSettings()}
          onChangeSettings={onChangeLocalHostSettings}
          onToggleMinimizeToTray={onToggleMinimizeToTray}
          onStart={onStartLocalHost}
          onStop={onStopLocalHost}
          onReprobe={onReprobeLocalHost}
        />
      )}

      {hosts.length === 0 ? (
        <div className="surface-card" style={{ padding: '48px 28px', textAlign: 'center' }}>
          <Monitor size={38} style={{ color: 'var(--text-secondary)', marginBottom: 12 }} />
          <h2 className="card-title" style={{ fontSize: 17 }}>
            {COPY.devices.emptyTitle}
          </h2>
          <p className="card-subtitle" style={{ maxWidth: 460, margin: '8px auto 0' }}>
            {COPY.devices.emptyDesc}
          </p>
        </div>
      ) : (
        <div className="host-grid">
          {hosts.map((host) => {
            const isThisMachine = Boolean(canHostDesktop && localHostStatus &&
              localHostStatus.lifecycle !== 'stopped' && localHostStatus.host_id === host.host_id);
            const ownedBySelf = selfControllingHostId === host.host_id;
            const occupiedByOther = host.active_session && !ownedBySelf;
            const cardState = ownedBySelf
              ? 'self'
              : occupiedByOther
                ? 'occupied'
                : host.online
                  ? 'online'
                  : 'offline';
            const primaryMon = host.monitors.find((m) => m.primary) ?? host.monitors[0];
            const occupierName = host.active_client_name || COPY.devices.otherControllerFallback;

            return (
              <article
                key={host.host_id}
                className="host-card"
                data-state={cardState}
                data-testid={`host-card-${host.host_id}`}
              >
                <div className="host-card-top">
                  <div className="host-card-title-wrap">
                    <div className="host-device-badge" aria-hidden="true">
                      {occupiedByOther ? <Lock size={18} /> : <Monitor size={18} />}
                    </div>
                    <div style={{ minWidth: 0 }}>
                      <div className="host-card-name" title={host.display_name}>
                        {host.display_name}
                      </div>
                      <div className="host-card-id mono">{host.host_id}</div>
                      {isThisMachine && <span className="pill host-card-local-badge" data-tone="accent">{COPY.devices.thisMachineBadge}</span>}
                    </div>
                  </div>

                  <span
                    className="pill"
                    data-tone={
                      ownedBySelf
                        ? 'accent'
                        : occupiedByOther
                          ? 'warn'
                          : host.online
                            ? 'ok'
                            : undefined
                    }
                    data-testid={`host-status-${host.host_id}`}
                  >
                    {(ownedBySelf || host.online) && !occupiedByOther && (
                      <span
                        className="status-dot"
                        data-tone={ownedBySelf ? 'accent' : 'ok'}
                        data-pulse="true"
                      />
                    )}
                    {ownedBySelf
                      ? COPY.devices.controllingBadge
                      : occupiedByOther
                        ? COPY.devices.occupiedBadge
                        : host.online
                          ? COPY.devices.onlineBadge
                          : COPY.devices.offlineBadge}
                  </span>
                </div>

                {occupiedByOther && (
                  <div
                    className="host-occupied-note"
                    data-testid={`host-occupied-note-${host.host_id}`}
                  >
                    <Lock size={13} />
                    <span>
                      {COPY.devices.occupiedByPrefix}{' '}
                      <strong>{occupierName}</strong> {COPY.devices.occupiedBySuffix}
                    </span>
                  </div>
                )}

                <div className="host-card-caps">
                  {primaryMon && (
                    <span className="pill mono">
                      {primaryMon.width}×{primaryMon.height} · {host.monitors.length}
                      {COPY.devices.monitorsUnit}
                    </span>
                  )}
                  {host.capabilities.audio && (
                    <span className="pill">
                      <Volume2 size={12} />
                      {COPY.devices.audioCap}
                    </span>
                  )}
                  {host.capabilities.clipboard && (
                    <span className="pill">
                      <Clipboard size={12} />
                      {COPY.devices.clipboardCap}
                    </span>
                  )}
                </div>

                <div className="host-card-footer">
                  <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
                    {ownedBySelf ? (
                      <>
                        <button
                          type="button"
                          className="btn btn-sm btn-primary"
                          onClick={onEnterSession}
                          data-testid={`enter-host-${host.host_id}`}
                        >
                          <Monitor size={14} />
                          <span>{COPY.devices.enterViewportAction}</span>
                        </button>
                        <button
                          type="button"
                          className="btn btn-sm btn-danger"
                          onClick={onDisconnectActive}
                          data-testid={`disconnect-host-${host.host_id}`}
                        >
                          <PhoneOff size={14} />
                          <span>{COPY.devices.disconnectAction}</span>
                        </button>
                      </>
                    ) : occupiedByOther ? (
                      <button
                        type="button"
                        className="btn btn-sm"
                        disabled
                        data-testid={`occupied-host-${host.host_id}`}
                      >
                        <Lock size={14} />
                        <span>{COPY.devices.occupiedButton}</span>
                      </button>
                    ) : isThisMachine ? (
                      <button type="button" className="btn btn-sm" disabled data-testid={`self-host-${host.host_id}`}>
                        <Lock size={14} />
                        <span>{COPY.devices.thisMachineButton}</span>
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="btn btn-sm btn-primary"
                        disabled={!signalingConnected || !host.online || isConnecting}
                        onClick={() => onConnect(host.host_id, false)}
                        data-testid={`connect-host-${host.host_id}`}
                      >
                        <PlugZap size={14} />
                        <span>
                          {isConnecting ? COPY.devices.connectingAction : COPY.devices.connectAction}
                        </span>
                      </button>
                    )}
                  </div>

                  <button
                    type="button"
                    className="btn btn-sm btn-ghost"
                    onClick={() => onUnbind(host.host_id)}
                    title={COPY.devices.unbindAction}
                    aria-label={`${COPY.devices.unbindAction} ${host.display_name}`}
                    disabled={occupiedByOther}
                    data-testid={`unbind-host-${host.host_id}`}
                  >
                    <Trash2 size={14} />
                  </button>
                </div>
              </article>
            );
          })}
        </div>
      )}
    </div>
  );
};
