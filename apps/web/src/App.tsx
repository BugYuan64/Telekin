/**
 * Telekin 网页控制端根业务编排组件（v2 邮箱账号登录、自动绑定与单设备控制）。
 *
 * 职责：
 * - 管理邮箱登录会话持久态与注销；
 * - 维护已认证 WebSocket 信令连接、本账号绑定设备目录及 WebRTC 远程会话状态机；
 * - 执行同账号单设备控制提示与一键切换确认；
 * - 串联连接配置、自定义 STUN/TURN 合并、双主题语义令牌持久化与平滑切换。
 */

import React, { useCallback, useEffect, useRef, useState } from 'react';

import { AuthView } from './components/auth/AuthView';
import { DevicesView } from './components/devices/DevicesView';
import { RemoteViewport } from './components/remote/RemoteViewport';
import { SettingsView } from './components/settings/SettingsView';
import { AppShell, type NavTab } from './components/shell/AppShell';
import { COPY } from './copy/zhCN';
import {
  loadAuthSession,
  loadClientSettings,
  resolveApiBaseUrl,
  resolveSignalingWsUrl,
  saveAuthSession,
  saveClientSettings,
  type AuthSession,
  type ClientSettings,
  type HostSummary,
  type IceServerConfig,
} from './protocol/messages';
import { logoutAccount, unbindDevice } from './rtc/authApi';
import { RemoteSessionController, type ConnectionStats } from './rtc/remoteSession';
import { SignalingClient, type SignalingStatus } from './rtc/signalingClient';
import {
  DEFAULT_THEMES,
  applyThemeToDocument,
  loadThemeState,
  saveThemeState,
  transitionThemeMode,
  type PersistedThemeState,
  type ThemeMode,
  type ThemeTokenKey,
} from './theme/themeStore';

type SessionLifecycle =
  | 'idle'
  | 'authenticating'
  | 'negotiating'
  | 'connected'
  | 'failed'
  | 'closed';

/** 装配登录和工作台，管理账号、信令、远程会话与本地配置的生命周期。 */
export const App: React.FC = () => {
  const [activeTab, setActiveTab] = useState<NavTab>('devices');
  const [settings, setSettings] = useState<ClientSettings>(loadClientSettings);
  const [themeState, setThemeState] = useState<PersistedThemeState>(loadThemeState);
  const [authSession, setAuthSession] = useState<AuthSession | null>(loadAuthSession);
  const [authNotice, setAuthNotice] = useState<string | null>(null);

  const [signalingStatus, setSignalingStatus] = useState<SignalingStatus>('disconnected');
  const [hosts, setHosts] = useState<HostSummary[]>([]);
  const [accountActiveHostId, setAccountActiveHostId] = useState<string | null>(null);
  const [pendingSwitchHostId, setPendingSwitchHostId] = useState<string | null>(null);
  const [activeHost, setActiveHost] = useState<HostSummary | null>(null);
  const [sessionState, setSessionState] = useState<SessionLifecycle>('idle');
  const [mediaStream, setMediaStream] = useState<MediaStream | null>(null);
  const [stats, setStats] = useState<ConnectionStats | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [remoteClipboardText, setRemoteClipboardText] = useState('');
  const [remoteClipboardNotice, setRemoteClipboardNotice] = useState<string | null>(null);

  const signalingRef = useRef<SignalingClient | null>(null);
  const sessionRef = useRef<RemoteSessionController | null>(null);
  const settingsRef = useRef<ClientSettings>(settings);
  settingsRef.current = settings;
  const themeStateRef = useRef<PersistedThemeState>(themeState);
  themeStateRef.current = themeState;

  useEffect(() => {
    applyThemeToDocument(themeState.mode, themeState.themes[themeState.mode]);
  }, []);

  /** 释放当前 RTC 会话并清空媒体状态，可选向信令端发送结束原因。 */
  const disposeActiveSession = useCallback((notifyServer: boolean, reason?: string) => {
    const existing = sessionRef.current;
    sessionRef.current = null;
    if (existing) {
      if (notifyServer) {
        signalingRef.current?.send({
          type: 'session_close',
          session_id: existing.sessionId,
          reason,
        });
      }
      existing.dispose();
    }
    setMediaStream(null);
    setStats(null);
  }, []);

  const signalingWsUrl = resolveSignalingWsUrl(settings.signalingUrl);
  const apiBaseUrl = resolveApiBaseUrl(settings.signalingUrl);
  const accessToken = authSession?.accessToken ?? null;

  useEffect(() => {
    if (!accessToken) {
      disposeActiveSession(false);
      setHosts([]);
      setAccountActiveHostId(null);
      setActiveHost(null);
      setSessionState('idle');
      setSignalingStatus('disconnected');
      return;
    }

    const client = new SignalingClient(signalingWsUrl, accessToken, {
      onStatusChange: (status) => {
        setSignalingStatus(status);
      },
      onAuthenticated: (user, nextHosts, nextActiveHostId) => {
        setAuthNotice(null);
        setHosts(nextHosts);
        setAccountActiveHostId(nextActiveHostId);
        setAuthSession((prev) => {
          if (!prev) return prev;
          const updated: AuthSession = { accessToken: prev.accessToken, user };
          saveAuthSession(updated);
          return updated;
        });
      },
      onAuthInvalid: (message) => {
        disposeActiveSession(false);
        saveAuthSession(null);
        setAuthSession(null);
        setAuthNotice(message || COPY.errors.auth_required);
      },
      onHostList: (nextHosts, nextActiveHostId) => {
        setHosts(nextHosts);
        setAccountActiveHostId(nextActiveHostId);
      },
      /** 接收控制授权后替换旧 RTC 会话并发起协商，失败时更新会话状态。 */
      onSessionAccepted: (sessionId, host, serverIce) => {
        setErrorMessage(null);
        setPendingSwitchHostId(null);
        setActiveHost(host);
        setAccountActiveHostId(host.host_id);
        setSessionState('negotiating');
        setActiveTab('session');
        disposeActiveSession(false);

        const mergedIce: IceServerConfig[] = [
          ...settingsRef.current.customIceServers,
          ...serverIce,
        ];

        const controller = new RemoteSessionController(sessionId, mergedIce, {
          onSendOffer: (sid, sdp) => {
            client.send({ type: 'rtc_offer', session_id: sid, sdp });
          },
          onSendIceCandidate: (sid, candidate, sdpMid, sdpMlineIndex) => {
            client.send({
              type: 'rtc_ice_candidate',
              session_id: sid,
              candidate,
              sdp_mid: sdpMid,
              sdp_mline_index: sdpMlineIndex,
            });
          },
          onMediaStream: (stream) => {
            setMediaStream(stream);
            setSessionState('connected');
          },
          onStats: (nextStats) => {
            setStats(nextStats);
            if (nextStats.connectionState === 'connected') {
              setSessionState('connected');
            }
          },
          onClipboardFromHost: (text) => {
            setRemoteClipboardText(text);
            setRemoteClipboardNotice(COPY.remote.clipboardSyncedFromHost);
            window.setTimeout(() => setRemoteClipboardNotice(null), 3000);
          },
          onDataChannelReady: () => {
            const cur = settingsRef.current;
            controller.updateStreamConfig({
              fps: cur.defaultFps,
              bitrate_kbps: cur.defaultBitrateKbps,
              max_width: cur.defaultMaxWidth,
            });
          },
          onConnectionClosed: (reason) => {
            setErrorMessage(reason);
            setSessionState('closed');
          },
        });

        sessionRef.current = controller;
        controller.startOffer().catch((err: unknown) => {
          setErrorMessage(err instanceof Error ? err.message : COPY.remote.offerCreateFailed);
          setSessionState('failed');
        });
      },
      /** 区分同账号切换确认与设备占用，其余拒绝原因按协议错误码展示。 */
      onSessionRejected: (hostId, code, reason, currentActiveHostId) => {
        setSessionState((prev) => (prev === 'authenticating' ? 'idle' : prev));
        if (code === 'already_controlling') {
          setAccountActiveHostId(currentActiveHostId);
          setPendingSwitchHostId(hostId);
          setErrorMessage(null);
          return;
        }
        if (code === 'host_busy') {
          setAccountActiveHostId(currentActiveHostId);
          setPendingSwitchHostId(null);
          setErrorMessage(reason || COPY.errors.host_busy);
          return;
        }
        setErrorMessage(COPY.errors[code] ?? reason);
      },
      /** 仅将 Answer 应用于对应会话，协商失败时更新错误状态。 */
      onRtcAnswer: (sessionId, sdp) => {
        if (sessionRef.current?.sessionId === sessionId) {
          sessionRef.current.handleRemoteAnswer(sdp).catch((err: unknown) => {
            setErrorMessage(err instanceof Error ? err.message : COPY.remote.answerApplyFailed);
            setSessionState('failed');
          });
        }
      },
      /** 仅转交当前会话的远端 ICE 候选，忽略无法使用的候选。 */
      onIceCandidate: (sessionId, candidate, sdpMid, sdpMlineIndex) => {
        if (sessionRef.current?.sessionId === sessionId) {
          sessionRef.current
            .addRemoteIceCandidate(candidate, sdpMid, sdpMlineIndex)
            .catch(() => undefined);
        }
      },
      /** 仅清理服务端指明的当前会话，按需展示关闭原因。 */
      onSessionClose: (sessionId, reason) => {
        if (sessionRef.current?.sessionId === sessionId) {
          disposeActiveSession(false);
          setActiveHost(null);
          setSessionState('closed');
          if (reason) {
            setErrorMessage(COPY.remote.sessionEndedWithReason(reason));
          }
        }
      },
      onError: (code, message) => {
        setErrorMessage(COPY.errors[code] ?? message);
      },
    });

    signalingRef.current = client;
    client.connect(signalingWsUrl, accessToken);

    return () => {
      disposeActiveSession(true, 'page_unloaded');
      client.disconnect();
      signalingRef.current = null;
    };
  }, [signalingWsUrl, accessToken, disposeActiveSession]);

  /** 保存有效登录会话并打开设备页，供信令连接使用新令牌。 */
  const handleAuthenticated = (session: AuthSession) => {
    saveAuthSession(session);
    setAuthSession(session);
    setAuthNotice(null);
    setErrorMessage(null);
    setActiveTab('devices');
  };

  /** 先清除本地账号与远程会话，再尝试吊销服务器令牌。 */
  const handleLogout = async () => {
    const token = authSession?.accessToken;
    disposeActiveSession(true, 'user_logout');
    signalingRef.current?.disconnect();
    saveAuthSession(null);
    setAuthSession(null);
    setHosts([]);
    setActiveHost(null);
    setAccountActiveHostId(null);
    setPendingSwitchHostId(null);
    setSessionState('idle');
    setErrorMessage(null);
    if (token) {
      await logoutAccount(apiBaseUrl, token);
    }
  };

  const selfControllingHostId =
    activeHost && (sessionState === 'connected' || sessionState === 'negotiating')
      ? activeHost.host_id
      : null;

  /** 检查设备占用及切换确认后请求控制权，信令不可用时恢复空闲状态。 */
  const handleConnectHost = (hostId: string, forceSwitch = false) => {
    setErrorMessage(null);
    const targetHost = hosts.find((h) => h.host_id === hostId);
    // 严格互斥：目标设备已被其他控制端占用时拒绝抢占
    if (targetHost?.active_session && selfControllingHostId !== hostId) {
      const who = targetHost.active_client_name || COPY.devices.otherControllerFallback;
      setErrorMessage(COPY.devices.occupiedAlert(who));
      return;
    }
    // 仅当本端自己正在控制另一台设备且未确认切换时，才提示一键切换
    if (!forceSwitch && selfControllingHostId && selfControllingHostId !== hostId) {
      setPendingSwitchHostId(hostId);
      return;
    }
    setPendingSwitchHostId(null);
    setSessionState('authenticating');
    const ok = signalingRef.current?.requestSession(hostId, settings.clientName, forceSwitch);
    if (!ok) {
      setSessionState('idle');
      setErrorMessage(COPY.signalingStatus.disconnected);
    }
  };

  /** 通知服务端并释放当前会话，清除设备选择与连接提示。 */
  const handleDisconnect = () => {
    disposeActiveSession(true, 'user_disconnected');
    setActiveHost(null);
    setAccountActiveHostId(null);
    setPendingSwitchHostId(null);
    setSessionState('idle');
    setErrorMessage(null);
  };

  /** 解绑当前账号下的设备，成功后刷新目录，失败时保留错误提示。 */
  const handleUnbindDevice = async (hostId: string) => {
    if (!authSession) return;
    setErrorMessage(null);
    try {
      await unbindDevice(apiBaseUrl, authSession.accessToken, hostId);
      if (activeHost?.host_id === hostId) {
        disposeActiveSession(false);
        setActiveHost(null);
        setSessionState('idle');
      }
      signalingRef.current?.requestHostList();
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : COPY.devices.unbindFailedFallback);
    }
  };

  /** 应用并持久化连接配置，信令地址变更会触发重连。 */
  const handleSaveSettings = (next: ClientSettings) => {
    setSettings(next);
    saveClientSettings(next);
  };

  /** 持久化目标主题，并在过渡提交时同步应用状态。 */
  const handleSwitchActiveTheme = (nextMode: ThemeMode) => {
    const prev = themeStateRef.current;
    const next: PersistedThemeState = { ...prev, mode: nextMode };
    themeStateRef.current = next;
    saveThemeState(next);
    transitionThemeMode(nextMode, next.themes[nextMode], () => {
      setThemeState(next);
    });
  };

  /** 更新指定主题的有效色值，编辑当前主题时同步写入页面变量。 */
  const handleUpdateThemeToken = (
    targetMode: ThemeMode,
    key: ThemeTokenKey,
    value: string,
  ) => {
    const normalized = value.toLowerCase();
    const prev = themeStateRef.current;
    const next: PersistedThemeState = {
      ...prev,
      themes: {
        ...prev.themes,
        [targetMode]: {
          ...prev.themes[targetMode],
          [key]: normalized,
        },
      },
    };
    themeStateRef.current = next;
    saveThemeState(next);
    setThemeState(next);
    if (targetMode === prev.mode) {
      applyThemeToDocument(prev.mode, next.themes[prev.mode]);
    }
  };

  /** 恢复所选主题的默认令牌，并在该主题启用时更新页面。 */
  const handleResetTheme = (targetMode: ThemeMode) => {
    const prev = themeStateRef.current;
    const next: PersistedThemeState = {
      ...prev,
      themes: {
        ...prev.themes,
        [targetMode]: { ...DEFAULT_THEMES[targetMode] },
      },
    };
    themeStateRef.current = next;
    saveThemeState(next);
    setThemeState(next);
    if (targetMode === prev.mode) {
      applyThemeToDocument(prev.mode, next.themes[prev.mode]);
    }
  };

  if (!authSession) {
    return (
      <AuthView
        signalingUrl={settings.signalingUrl}
        clientName={settings.clientName}
        themeMode={themeState.mode}
        noticeMessage={authNotice}
        onUpdateSignalingUrl={(nextUrl) =>
          handleSaveSettings({ ...settings, signalingUrl: nextUrl })
        }
        onToggleThemeMode={() =>
          handleSwitchActiveTheme(themeState.mode === 'dark' ? 'light' : 'dark')
        }
        onAuthenticated={handleAuthenticated}
      />
    );
  }

  return (
    <AppShell
      user={authSession.user}
      activeTab={activeTab}
      onSelectTab={setActiveTab}
      signalingStatus={signalingStatus}
      onlineHostCount={hosts.filter((h) => h.online).length}
      hasActiveSession={sessionState === 'connected' || sessionState === 'negotiating'}
      themeMode={themeState.mode}
      onToggleThemeMode={() =>
        handleSwitchActiveTheme(themeState.mode === 'dark' ? 'light' : 'dark')
      }
      onLogout={handleLogout}
    >
      {activeTab === 'devices' && (
        <DevicesView
          user={authSession.user}
          signalingWsUrl={signalingWsUrl}
          hosts={hosts}
          selfControllingHostId={selfControllingHostId}
          accountActiveHostId={accountActiveHostId}
          pendingSwitchHostId={pendingSwitchHostId}
          signalingConnected={signalingStatus === 'connected'}
          isConnecting={sessionState === 'authenticating'}
          errorMessage={errorMessage}
          onRefresh={() => signalingRef.current?.requestHostList()}
          onConnect={handleConnectHost}
          onCancelSwitch={() => setPendingSwitchHostId(null)}
          onEnterSession={() => setActiveTab('session')}
          onDisconnectActive={handleDisconnect}
          onUnbind={handleUnbindDevice}
        />
      )}

      {activeTab === 'session' && (
        <RemoteViewport
          host={activeHost}
          sessionState={sessionState}
          sessionController={sessionRef.current}
          mediaStream={mediaStream}
          stats={stats}
          remoteClipboardText={remoteClipboardText}
          remoteClipboardNotice={remoteClipboardNotice}
          defaultStreamConfig={{
            fps: settings.defaultFps,
            bitrate_kbps: settings.defaultBitrateKbps,
            max_width: settings.defaultMaxWidth,
          }}
          errorMessage={errorMessage}
          onGoDevices={() => setActiveTab('devices')}
          onDisconnect={handleDisconnect}
        />
      )}

      {activeTab === 'settings' && (
        <SettingsView
          settings={settings}
          onSaveSettings={handleSaveSettings}
          themeState={themeState}
          onSwitchActiveTheme={handleSwitchActiveTheme}
          onUpdateThemeToken={handleUpdateThemeToken}
          onResetTheme={handleResetTheme}
        />
      )}
    </AppShell>
  );
};
