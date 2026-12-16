/**
 * Telekin 网页控制端根业务编排组件（v2 邮箱账号登录、自动绑定与单设备控制）。
 *
 * 职责：
 * - 管理邮箱登录会话持久态与注销；
 * - 维护已认证 WebSocket 信令连接、本账号绑定设备目录及 WebRTC 远程会话状态机；
 * - 管理 Windows 本机被控服务及其原生状态订阅；
 * - 执行同账号单设备控制提示与一键切换确认；
 * - 串联连接配置、自定义 STUN/TURN 合并、双主题语义令牌持久化与平滑切换。
 */

import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { AuthView } from './components/auth/AuthView';
import { DevicesView } from './components/devices/DevicesView';
import {
  clearInboundControlHistory,
  clearOutboundSessionHistory,
  loadInboundControlHistory,
  loadOutboundSessionHistory,
  recordInboundControl,
  recordOutboundSession,
  type InboundControlRecord,
  type OutboundSessionOutcome,
  type OutboundSessionRecord,
} from './components/devices/SessionHistory';
import { RemoteViewport } from './components/remote/RemoteViewport';
import { SettingsView } from './components/settings/SettingsView';
import { AppShell, type NavTab } from './components/shell/AppShell';
import { COPY } from './copy/zhCN';
import {
  getLocalHostStatus,
  getRuntimePlatform,
  isMobileOrTouchClient,
  isTauriRuntime,
  probeLocalHostEnv,
  respondHostConsent,
  setMiniWindowMode,
  setMinimizeToTray,
  startLocalHost,
  stopLocalHost,
  subscribeHostConsentRequests,
  subscribeLocalHostStatus,
  type HostConsentDecision,
  type HostConsentRequestEvent,
  type LocalHostEnvInfo,
  type LocalHostStatusSnapshot,
  type RuntimePlatformInfo,
} from './desktop/tauriBridge';
import {
  DEFAULT_SIGNALING_WS_URL,
  STREAM_CONFIG_SCHEMA_VERSION,
  createDefaultClientSettings,
  getDefaultSignalingWsUrl,
  getOrCreateClientDeviceInfo,
  getRememberedMonitorIndex,
  isValidSignalingWsUrl,
  loadAuthSession,
  loadClientSettings,
  loadHostSecurityPrefs,
  loadLocalHostSettings,
  recordRecentHostId,
  resolveApiBaseUrl,
  resolveDefaultStreamConfig,
  resolveSignalingWsUrl,
  saveAuthSession,
  saveClientSettings,
  saveHostSecurityPrefs,
  saveLocalHostSettings,
  type AuthSession,
  type ClientDeviceSummary,
  type ClientSettings,
  type ClipboardSyncPayload,
  type HostSecurityPrefs,
  type HostSummary,
  type IceServerConfig,
  type LocalHostSettings,
  type QualityTier,
  type SessionConsentState,
} from './protocol/messages';
import { logoutAccount, unbindDevice } from './rtc/authApi';
import { RemoteSessionController, type ConnectionStats, type IcePathKind } from './rtc/remoteSession';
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
  type ThemeTokens,
} from './theme/themeStore';

type SessionLifecycle =
  | 'idle'
  | 'authenticating'
  | 'pending_consent'
  | 'negotiating'
  | 'connected'
  | 'failed'
  | 'closed';

/** 提取 Tauri 的字符串错误或 JS 异常消息，未知异常使用集中文案。 */
function localHostErrorMessage(error: unknown, fallback: string): string {
  if (typeof error === 'string') return error.trim() || fallback;
  return error instanceof Error ? error.message || fallback : fallback;
}

/** 装配登录和工作台，管理账号、信令、远程会话与本地配置的生命周期。 */
export const App: React.FC = () => {
  const [activeTab, setActiveTab] = useState<NavTab>('devices');
  const [settings, setSettings] = useState<ClientSettings>(() =>
    loadClientSettings(undefined, { isMobileClient: isMobileOrTouchClient() }),
  );
  const [themeState, setThemeState] = useState<PersistedThemeState>(loadThemeState);
  const [authSession, setAuthSession] = useState<AuthSession | null>(loadAuthSession);
  const [authNotice, setAuthNotice] = useState<string | null>(null);
  const [platform, setPlatform] = useState<RuntimePlatformInfo>({
    is_tauri: false, os: 'web', can_host_desktop: false, app_version: 'web',
  });
  const [localHostSettings, setLocalHostSettings] = useState<LocalHostSettings>(loadLocalHostSettings);
  const [hostSecurityPrefs, setHostSecurityPrefs] = useState<HostSecurityPrefs>(loadHostSecurityPrefs);
  const [hostConsentRequest, setHostConsentRequest] = useState<HostConsentRequestEvent | null>(null);
  const [localHostEnv, setLocalHostEnv] = useState<LocalHostEnvInfo | null>(null);
  const [localHostStatus, setLocalHostStatus] = useState<LocalHostStatusSnapshot | null>(null);
  const [localHostBusy, setLocalHostBusy] = useState<'starting' | 'stopping' | 'probing' | null>(null);
  const [localHostError, setLocalHostError] = useState<string | null>(null);

  const [signalingStatus, setSignalingStatus] = useState<SignalingStatus>('disconnected');
  const [hosts, setHosts] = useState<HostSummary[]>([]);
  const [clientDevices, setClientDevices] = useState<ClientDeviceSummary[]>([]);
  const [accountActiveHostId, setAccountActiveHostId] = useState<string | null>(null);
  const [pendingSwitchHostId, setPendingSwitchHostId] = useState<string | null>(null);
  const [lastTargetHostId, setLastTargetHostId] = useState<string | null>(null);
  const [activeHost, setActiveHost] = useState<HostSummary | null>(null);
  const [sessionState, setRenderedSessionState] = useState<SessionLifecycle>('idle');
  const sessionStateRef = useRef<SessionLifecycle>('idle');
  const [consentState, setConsentState] = useState<SessionConsentState | null>(null);
  const consentStateRef = useRef<SessionConsentState | null>(null);
  consentStateRef.current = consentState;
  const [mediaStream, setMediaStream] = useState<MediaStream | null>(null);
  const [stats, setStats] = useState<ConnectionStats | null>(null);
  const [slowNegotiationNotice, setSlowNegotiationNotice] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [remoteClipboardText, setRemoteClipboardText] = useState('');
  const [remoteClipboardPayload, setRemoteClipboardPayload] = useState<ClipboardSyncPayload | null>(null);
  const [remoteClipboardNotice, setRemoteClipboardNotice] = useState<string | null>(null);
  const [outboundHistory, setOutboundHistory] = useState<OutboundSessionRecord[]>(loadOutboundSessionHistory);
  const [inboundHistory, setInboundHistory] = useState<InboundControlRecord[]>(loadInboundControlHistory);

  const signalingRef = useRef<SignalingClient | null>(null);
  const activeSessionMetaRef = useRef<{
    hostId: string;
    hostName: string;
    startedAtMs: number;
    icePath?: IcePathKind;
  } | null>(null);
  const inboundControlStartRef = useRef<{ clientName: string; startedAtMs: number } | null>(null);
  const localHostSettingsRef = useRef(localHostSettings);
  localHostSettingsRef.current = localHostSettings;
  const hostSecurityPrefsRef = useRef(hostSecurityPrefs);
  hostSecurityPrefsRef.current = hostSecurityPrefs;
  const localHostStatusRef = useRef<LocalHostStatusSnapshot | null>(null);
  const localHostEventVersion = useRef(0);
  const localHostStartRef = useRef<Promise<LocalHostStatusSnapshot> | null>(null);
  const manualHostStopRef = useRef(false);
  const failedAutoHostStartRef = useRef<string | null>(null);
  const logoutPending = useRef(false);
  const sessionRef = useRef<RemoteSessionController | null>(null);
  const settingsRef = useRef<ClientSettings>(settings);
  settingsRef.current = settings;
  const latestRequestedThemeRef = useRef(themeState);

  useEffect(() => {
    const { mode, themes } = latestRequestedThemeRef.current;
    applyThemeToDocument(mode, themes[mode]);
  }, []);

  /** Keeps signaling callbacks synchronized with lifecycle changes before React renders. */
  const setSessionState = useCallback((state: SessionLifecycle) => {
    sessionStateRef.current = state;
    setRenderedSessionState(state);
  }, []);

  useEffect(() => {
    let active = true;
    void getRuntimePlatform().then((next) => {
      if (active) setPlatform(next);
    });
    return () => { active = false; };
  }, []);

  useEffect(() => {
    if (platform.can_host_desktop) saveLocalHostSettings(localHostSettings);
  }, [platform.can_host_desktop, localHostSettings]);

  const handleChangeHostSecurityPrefs = useCallback((next: HostSecurityPrefs) => {
    setHostSecurityPrefs(next);
    saveHostSecurityPrefs(next);
  }, []);

  /** 订阅 Windows 桌面端被控接入本机确认弹窗事件。 */
  useEffect(() => {
    if (!platform.can_host_desktop) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    void subscribeHostConsentRequests((req) => {
      if (active) setHostConsentRequest(req);
    }).then((unsubscribe) => {
      if (!active) unsubscribe();
      else unlisten = unsubscribe;
    }).catch(() => undefined);
    return () => {
      active = false;
      unlisten?.();
    };
  }, [platform.can_host_desktop]);

  /** 回复被控端接入弹窗决定；选择永久信任时持久化写入 trustedClients。 */
  const handleHostConsentDecision = useCallback(async (decision: HostConsentDecision) => {
    const req = hostConsentRequest;
    if (!req) return;
    setHostConsentRequest(null);
    if (decision === 'approve_and_trust' && req.client_name.trim()) {
      const clientName = req.client_name.trim();
      setHostSecurityPrefs((current) => {
        const next: HostSecurityPrefs = {
          ...current,
          trustedClients: current.trustedClients.includes(clientName)
            ? current.trustedClients
            : [...current.trustedClients, clientName],
        };
        saveHostSecurityPrefs(next);
        return next;
      });
    }
    await respondHostConsent(req.session_id, decision);
  }, [hostConsentRequest]);

  /** 合并事件或 IPC 返回的快照，仅在服务上线或停止时刷新设备目录，并记录本机受控历史。 */
  const applyLocalHostStatus = useCallback((next: LocalHostStatusSnapshot) => {
    const previous = localHostStatusRef.current;
    localHostStatusRef.current = next;
    setLocalHostStatus(next);
    if (next.lifecycle === 'controlling') {
      const clientName = next.active_client_name?.trim() || COPY.devices.otherControllerFallback;
      if (!inboundControlStartRef.current || inboundControlStartRef.current.clientName !== clientName) {
        if (inboundControlStartRef.current) {
          setInboundHistory(
            recordInboundControl({
              clientName: inboundControlStartRef.current.clientName,
              startedAtMs: inboundControlStartRef.current.startedAtMs,
              endedAtMs: Date.now(),
            }),
          );
        }
        inboundControlStartRef.current = { clientName, startedAtMs: Date.now() };
      }
    } else if (inboundControlStartRef.current) {
      setInboundHistory(
        recordInboundControl({
          clientName: inboundControlStartRef.current.clientName,
          startedAtMs: inboundControlStartRef.current.startedAtMs,
          endedAtMs: Date.now(),
        }),
      );
      inboundControlStartRef.current = null;
    }
    if (previous?.lifecycle !== next.lifecycle && (next.lifecycle === 'online' || next.lifecycle === 'stopped')) {
      signalingRef.current?.requestHostList();
    }
  }, []);

  /** 接收环境探测结果，仅在用户尚未配置名称和 ID 时采用系统默认值。 */
  const applyLocalHostEnv = useCallback((env: LocalHostEnvInfo) => {
    setLocalHostEnv(env);
    setLocalHostSettings((current) => {
      const hostId = current.hostId.trim() ? current.hostId : env.default_host_id;
      const displayName = current.displayName.trim() ? current.displayName : env.default_display_name;
      return hostId === current.hostId && displayName === current.displayName
        ? current
        : { ...current, hostId, displayName };
    });
  }, []);

  /** 先注册事件再查询初始快照，以免加载期间漏掉原生服务的状态变化。 */
  useEffect(() => {
    if (!platform.can_host_desktop) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    const reportError = (error: unknown) => {
      if (active) setLocalHostError(localHostErrorMessage(error, COPY.localHost.startFailedFallback));
    };

    void (async () => {
      try {
        const unsubscribe = await subscribeLocalHostStatus((snapshot) => {
          if (!active) return;
          localHostEventVersion.current += 1;
          applyLocalHostStatus(snapshot);
        });
        if (!active) {
          unsubscribe();
          return;
        }
        unlisten = unsubscribe;
      } catch (error) {
        reportError(error);
      }
      if (!active) return;
      const version = localHostEventVersion.current;
      const status = await getLocalHostStatus();
      if (active && localHostEventVersion.current === version) applyLocalHostStatus(status);
    })().catch(reportError);

    setLocalHostBusy('probing');
    void probeLocalHostEnv(localHostSettingsRef.current.ffmpegPath)
      .then((env) => { if (active) applyLocalHostEnv(env); })
      .catch(reportError)
      .finally(() => { if (active) setLocalHostBusy(null); });
    void setMinimizeToTray(localHostSettingsRef.current.minimizeToTray).catch(reportError);

    return () => {
      active = false;
      unlisten?.();
    };
  }, [platform.can_host_desktop, applyLocalHostEnv, applyLocalHostStatus]);

  /** 释放当前 RTC 会话并清空媒体状态，可选向信令端发送结束原因并记录会话历史。 */
  const disposeActiveSession = useCallback(
    (notifyServer: boolean, reason?: string, outcome: OutboundSessionOutcome = 'normal') => {
      const existing = sessionRef.current;
      sessionRef.current = null;
      const meta = activeSessionMetaRef.current;
      activeSessionMetaRef.current = null;
      if (meta) {
        setOutboundHistory(
          recordOutboundSession({
            hostId: meta.hostId,
            hostName: meta.hostName,
            startedAtMs: meta.startedAtMs,
            endedAtMs: Date.now(),
            outcome,
            icePath: meta.icePath,
          }),
        );
      }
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
      setConsentState(null);
      setSlowNegotiationNotice(null);
      void setMiniWindowMode({ enabled: false, alwaysOnTop: false });
    },
    [],
  );

  const signalingWsUrl = resolveSignalingWsUrl(settings.signalingUrl);
  const apiBaseUrl = resolveApiBaseUrl(settings.signalingUrl);
  const accessToken = authSession?.accessToken ?? null;
  const accountEmail = authSession?.user.email;
  const localHostId = localHostStatus?.host_id || localHostSettings.hostId || localHostEnv?.default_host_id || null;
  const linkedHostId = platform.os === 'windows' && platform.can_host_desktop ? localHostId : null;
  const currentDeviceInfo = useMemo(() => {
    const customName = settings.clientName === createDefaultClientSettings().clientName ? undefined : settings.clientName;
    return getOrCreateClientDeviceInfo({ platformOs: platform.os, isTauri: platform.is_tauri, customName, linkedHostId });
  }, [platform.os, platform.is_tauri, settings.clientName, linkedHostId]);
  const currentDeviceInfoRef = useRef(currentDeviceInfo);
  currentDeviceInfoRef.current = currentDeviceInfo;
  const isMobileClient = isMobileOrTouchClient(platform.os);
  const isMobileClientRef = useRef(isMobileClient);
  isMobileClientRef.current = isMobileClient;
  const hasActiveSession = sessionState === 'pending_consent' || sessionState === 'negotiating' || sessionState === 'connected';
  const immersiveSession = isMobileClient && activeTab === 'session' && hasActiveSession;

  useEffect(() => {
    if (!accessToken) {
      disposeActiveSession(false);
      setHosts([]);
      setClientDevices([]);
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
      onAuthenticated: (user, nextHosts, nextActiveHostId, nextClientDevices) => {
        setAuthNotice(null);
        setHosts(nextHosts);
        setClientDevices(nextClientDevices);
        setAccountActiveHostId(nextActiveHostId);
        if (!nextActiveHostId && (sessionStateRef.current === 'authenticating'
          || sessionStateRef.current === 'pending_consent'
          || sessionStateRef.current === 'negotiating')) {
          disposeActiveSession(false);
          setActiveHost(null);
          setPendingSwitchHostId(null);
          setErrorMessage(null);
          setSessionState('idle');
        }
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
      onHostList: (nextHosts, nextActiveHostId, nextClientDevices) => {
        setHosts(nextHosts);
        setClientDevices(nextClientDevices);
        setAccountActiveHostId(nextActiveHostId);
      },
      /** 接收控制授权后替换旧 RTC 会话并发起协商，失败时更新会话状态。 */
      onSessionAccepted: (sessionId, host, serverIce) => {
        setErrorMessage(null);
        setPendingSwitchHostId(null);
        setConsentState(null);
        setActiveHost(host);
        setLastTargetHostId(host.host_id);
        recordRecentHostId(host.host_id);
        setAccountActiveHostId(host.host_id);
        setSessionState('negotiating');
        setActiveTab('session');
        disposeActiveSession(false);
        activeSessionMetaRef.current = {
          hostId: host.host_id,
          hostName: host.display_name,
          startedAtMs: Date.now(),
        };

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
            if (consentStateRef.current?.status !== 'pending') {
              setSessionState('connected');
            }
          },
          onStats: (nextStats) => {
            setStats(nextStats);
            if (activeSessionMetaRef.current) {
              activeSessionMetaRef.current.icePath = nextStats.icePath;
            }
            if (nextStats.iceState === 'connected' || nextStats.iceState === 'completed') {
              setSlowNegotiationNotice(null);
            }
            if (nextStats.connectionState === 'connected' && sessionStateRef.current !== 'pending_consent') {
              setSessionState('connected');
            }
          },
          onNegotiationSlow: (iceState) => {
            if (sessionRef.current === controller) {
              setSlowNegotiationNotice(COPY.remote.negotiationSlowNotice(iceState));
            }
          },
          onClipboardPayloadFromHost: (payload) => {
            setRemoteClipboardPayload(payload);
            setRemoteClipboardText(payload.text);
            setRemoteClipboardNotice(
              payload.image_png_base64
                ? COPY.remote.clipboardImageSyncedFromHost
                : COPY.remote.clipboardSyncedFromHost,
            );
            window.setTimeout(() => setRemoteClipboardNotice(null), 3000);
          },
          onClipboardFromHost: (text) => {
            setRemoteClipboardText(text);
          },
          onDataChannelReady: () => {
            const resolved = resolveDefaultStreamConfig(settingsRef.current, isMobileClientRef.current);
            const rememberedMonitor = getRememberedMonitorIndex(host.host_id, host.monitors);
            controller.updateStreamConfig({
              ...resolved,
              ...(rememberedMonitor !== undefined ? { monitor_index: rememberedMonitor } : {}),
            });
          },
          onConnectionClosed: (reason) => {
            if (sessionRef.current !== controller) return;
            disposeActiveSession(true, 'rtc_connection_closed');
            setErrorMessage(reason);
            setSessionState('closed');
          },
        });

        controller.setConsentStateListener((state) => {
          if (sessionRef.current !== controller) return;
          setConsentState(state);
          if (state.status === 'pending') {
            setSessionState('pending_consent');
          } else if (state.status === 'approved') {
            setSessionState(sessionStateRef.current === 'connected' ? 'connected' : 'negotiating');
          } else if (state.status === 'rejected') {
            disposeActiveSession(false, 'consent_rejected', 'rejected');
            setErrorMessage(state.reason || COPY.errors.unauthorized);
            setSessionState('closed');
          }
        });

        sessionRef.current = controller;
        controller.startOffer().catch((err: unknown) => {
          if (sessionRef.current !== controller) return;
          disposeActiveSession(false, 'offer_failed', 'failed');
          setErrorMessage(err instanceof Error ? err.message : COPY.remote.offerCreateFailed);
          setSessionState('failed');
        });
      },
      /** 区分同账号切换确认与设备占用，其余拒绝原因按协议错误码展示。 */
      onSessionRejected: (hostId, code, reason, currentActiveHostId) => {
        if (sessionStateRef.current === 'authenticating') setSessionState('idle');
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
        const controller = sessionRef.current;
        if (controller?.sessionId === sessionId) {
          controller.handleRemoteAnswer(sdp).catch((err: unknown) => {
            if (sessionRef.current !== controller) return;
            disposeActiveSession(false, 'answer_failed', 'failed');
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
    }, currentDeviceInfoRef.current);

    signalingRef.current = client;
    client.connect(signalingWsUrl, accessToken);

    return () => {
      disposeActiveSession(true, 'page_unloaded');
      client.disconnect();
      signalingRef.current = null;
    };
  }, [signalingWsUrl, accessToken, disposeActiveSession, setSessionState]);

  /** 设备资料变化时更新下次认证信息，空闲时可立即用新连接补齐绑定。 */
  useEffect(() => {
    const client = signalingRef.current;
    if (!client?.setDeviceInfo(currentDeviceInfo)) return;
    if (!hasActiveSession && sessionState !== 'authenticating' && signalingStatus === 'connected' && !logoutPending.current) {
      client.connect();
    }
  }, [currentDeviceInfo, hasActiveSession, sessionState, signalingStatus]);

  /** 保存有效登录会话并打开设备页，供信令连接使用新令牌。 */
  const handleAuthenticated = (session: AuthSession) => {
    manualHostStopRef.current = false;
    failedAutoHostStartRef.current = null;
    saveAuthSession(session);
    setAuthSession(session);
    setAuthNotice(null);
    setErrorMessage(null);
    setActiveTab('devices');
  };

  /** 按当前 FFmpeg 路径重新探测，失败时在本机面板展示原因。 */
  const handleReprobeLocalHost = async () => {
    failedAutoHostStartRef.current = null;
    setLocalHostBusy('probing');
    setLocalHostError(null);
    try {
      applyLocalHostEnv(await probeLocalHostEnv(localHostSettingsRef.current.ffmpegPath));
    } catch (error) {
      setLocalHostError(localHostErrorMessage(error, COPY.localHost.startFailedFallback));
    } finally {
      setLocalHostBusy(null);
    }
  };

  /** 即时同步切换后的托盘偏好，持久化由本机设置统一处理。 */
  const handleToggleMinimizeToTray = useCallback((checked: boolean) => {
    void setMinimizeToTray(checked).catch((error: unknown) => {
      setLocalHostError(localHostErrorMessage(error, COPY.localHost.startFailedFallback));
    });
  }, []);

  /** 使用当前账号与本机偏好启动服务，优先采用实时事件中的新快照。 */
  const handleStartLocalHost = useCallback(async (): Promise<boolean> => {
    if (!accessToken || !accountEmail || localHostBusy || localHostStartRef.current || logoutPending.current) return false;
    if (!isValidSignalingWsUrl(signalingWsUrl)) {
      setLocalHostError(COPY.localHost.serverUrlMissing);
      return false;
    }
    setLocalHostBusy('starting');
    setLocalHostError(null);
    const current = localHostSettingsRef.current;
    const security = hostSecurityPrefsRef.current;
    const version = localHostEventVersion.current;
    try {
      const start = startLocalHost({
        signaling_url: signalingWsUrl,
        access_token: accessToken,
        email: accountEmail,
        host_id: current.hostId.trim() || localHostEnv?.default_host_id || '',
        display_name: current.displayName.trim() || localHostEnv?.default_display_name || '',
        fps: current.fps,
        bitrate_kbps: current.bitrateKbps,
        max_width: current.maxWidth,
        monitor_index: current.monitorIndex,
        encoder: current.encoder,
        audio_enabled: current.audioEnabled,
        clipboard_enabled: current.clipboardEnabled,
        ffmpeg_path: current.ffmpegPath.trim() || undefined,
        minimize_to_tray: current.minimizeToTray,
        require_consent: security.requireConsent,
        trusted_clients: security.trustedClients,
        file_receive_dir: security.fileReceiveDir.trim() || undefined,
      });
      localHostStartRef.current = start;
      const next = await start;
      if (localHostEventVersion.current === version) applyLocalHostStatus(next);
      const trayPreference = localHostSettingsRef.current.minimizeToTray;
      if (trayPreference !== current.minimizeToTray) handleToggleMinimizeToTray(trayPreference);
      return true;
    } catch (error) {
      setLocalHostError(localHostErrorMessage(error, COPY.localHost.startFailedFallback));
      return false;
    } finally {
      localHostStartRef.current = null;
      setLocalHostBusy(null);
    }
  }, [accessToken, accountEmail, localHostBusy, signalingWsUrl, localHostEnv, applyLocalHostStatus, handleToggleMinimizeToTray]);

  const autoHostStartKey = JSON.stringify([
    accessToken, signalingWsUrl, localHostSettings.hostId, localHostSettings.ffmpegPath, localHostSettings.encoder,
  ]);

  /** 登录且本机环境就绪后自动上线，失败时等待账号、配置或环境变化。 */
  useEffect(() => {
    if (!localHostSettings.autoHostOnLogin) failedAutoHostStartRef.current = null;
    if (platform.can_host_desktop && accessToken && signalingStatus === 'connected'
      && localHostEnv?.ffmpeg_available && localHostSettings.autoHostOnLogin && !manualHostStopRef.current
      && localHostStatus?.lifecycle === 'stopped' && !localHostBusy && !localHostStartRef.current
      && !logoutPending.current && failedAutoHostStartRef.current !== autoHostStartKey) {
      failedAutoHostStartRef.current = autoHostStartKey;
      void handleStartLocalHost().then((started) => {
        if (started && failedAutoHostStartRef.current === autoHostStartKey) failedAutoHostStartRef.current = null;
      });
    }
  }, [accessToken, autoHostStartKey, handleStartLocalHost, localHostBusy, localHostEnv?.ffmpeg_available,
    localHostSettings.autoHostOnLogin, localHostStatus?.lifecycle, platform.can_host_desktop, signalingStatus]);

  /** 用户手动启动时恢复后续登录自动上线的偏好。 */
  const handleManualStartLocalHost = async () => {
    manualHostStopRef.current = false;
    failedAutoHostStartRef.current = autoHostStartKey;
    if (!localHostSettingsRef.current.autoHostOnLogin) {
      setLocalHostSettings((current) => ({ ...current, autoHostOnLogin: true }));
    }
    if (await handleStartLocalHost()) failedAutoHostStartRef.current = null;
  };

  /** 停止服务并刷新快照，失败时保留账号以便重试。 */
  const stopLocalHostInternal = async (): Promise<boolean> => {
    setLocalHostBusy('stopping');
    setLocalHostError(null);
    const version = localHostEventVersion.current;
    try {
      const next = await stopLocalHost();
      if (localHostEventVersion.current === version) applyLocalHostStatus(next);
      return true;
    } catch (error) {
      setLocalHostError(localHostErrorMessage(error, COPY.localHost.stopFailedFallback));
      setActiveTab('devices');
      return false;
    } finally {
      setLocalHostBusy(null);
    }
  };

  /** 用户手动停止时保留暂停偏好，直到再次手动启动。 */
  const handleStopLocalHost = async (): Promise<boolean> => {
    manualHostStopRef.current = true;
    setLocalHostSettings((current) => ({ ...current, autoHostOnLogin: false }));
    return stopLocalHostInternal();
  };

  /** 停止本机被控服务后清除会话，再尝试吊销服务器令牌。 */
  const handleLogout = async () => {
    if (logoutPending.current) return;
    if (platform.can_host_desktop || isTauriRuntime()) {
      logoutPending.current = true;
      const canHost = platform.can_host_desktop || (await getRuntimePlatform()).can_host_desktop;
      const pendingStart = localHostStartRef.current;
      await pendingStart?.catch(() => undefined);
      if (canHost && (pendingStart || localHostStatusRef.current?.lifecycle !== 'stopped') && !(await stopLocalHostInternal())) {
        logoutPending.current = false;
        return;
      }
    }
    const token = authSession?.accessToken;
    disposeActiveSession(true, 'user_logout');
    signalingRef.current?.disconnect();
    saveAuthSession(null);
    setAuthSession(null);
    setHosts([]);
    setClientDevices([]);
    setActiveHost(null);
    setAccountActiveHostId(null);
    setPendingSwitchHostId(null);
    setSessionState('idle');
    setErrorMessage(null);
    logoutPending.current = false;
    if (token && apiBaseUrl) {
      await logoutAccount(apiBaseUrl, token);
    }
  };

  const selfControllingHostId =
    activeHost && (sessionState === 'connected' || sessionState === 'negotiating' || sessionState === 'pending_consent')
      ? activeHost.host_id
      : null;

  /** 检查设备占用及切换确认后请求控制权，信令不可用时恢复空闲状态。 */
  const handleConnectHost = (hostId: string, forceSwitch = false) => {
    setErrorMessage(null);
    const local = localHostStatusRef.current;
    if (platform.can_host_desktop && local && local.lifecycle !== 'stopped' && local.host_id === hostId) {
      setPendingSwitchHostId(null);
      setErrorMessage(COPY.devices.thisMachineSelfBlocked);
      return;
    }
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
    setConsentState(null);
    setLastTargetHostId(hostId);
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

  /** 取消正在发起或等待同意的远程连接并返回设备目录。 */
  const handleCancelConnect = () => {
    handleDisconnect();
    setActiveTab('devices');
  };

  /** 重试连接最近一次目标主机。 */
  const handleRetryConnect = () => {
    const targetId = activeHost?.host_id ?? lastTargetHostId;
    if (targetId) {
      handleConnectHost(targetId, false);
    }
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

  /** 关闭一次性的 v1 -> v2 画质默认升级提示并持久化。 */
  const handleDismissMigrationNotice = useCallback(() => {
    setSettings((current) => {
      if (!current.streamConfigMigrationNotice) return current;
      const next: ClientSettings = { ...current, streamConfigMigrationNotice: null };
      saveClientSettings(next);
      return next;
    });
  }, []);

  /** 记住用户在远控会话内主动调节的画质档位、帧率与码率覆盖，避免后续重连被默认值覆盖。 */
  const handlePersistStreamConfig = useCallback((patch: {
    qualityTier: QualityTier;
    fps: number;
    maxWidth: number;
    bitrateKbps: number;
    customBitrateKbps: number | null;
    allowHighFps: boolean;
  }) => {
    setSettings((current) => {
      const next: ClientSettings = {
        ...current,
        streamConfigVersion: STREAM_CONFIG_SCHEMA_VERSION,
        streamConfigCustomized: true,
        defaultQualityTier: patch.qualityTier,
        defaultFps: patch.fps,
        defaultMaxWidth: patch.maxWidth,
        defaultBitrateKbps: patch.bitrateKbps,
        customBitrateKbps: patch.customBitrateKbps,
        allowHighFps: patch.allowHighFps,
        streamConfigMigrationNotice: null,
      };
      saveClientSettings(next);
      return next;
    });
  }, []);

  /** 持久化目标主题，并在过渡提交时同步应用状态。 */
  const handleSwitchActiveTheme = (nextMode: ThemeMode) => {
    const next = { ...latestRequestedThemeRef.current, mode: nextMode };
    latestRequestedThemeRef.current = next;
    saveThemeState(next);
    transitionThemeMode(nextMode, () => latestRequestedThemeRef.current.themes[nextMode], () => {
      setThemeState(latestRequestedThemeRef.current);
    });
  };

  /** Toggles from the latest request even while a view transition is pending. */
  const handleToggleThemeMode = () => {
    handleSwitchActiveTheme(latestRequestedThemeRef.current.mode === 'dark' ? 'light' : 'dark');
  };

  /** Saves token edits and refreshes the theme currently visible during a transition. */
  const updateThemeTokens = (targetMode: ThemeMode, tokens: ThemeTokens) => {
    const previous = latestRequestedThemeRef.current;
    const next = { ...previous, themes: { ...previous.themes, [targetMode]: tokens } };
    latestRequestedThemeRef.current = next;
    saveThemeState(next);
    setThemeState((current) => ({ ...current, themes: next.themes }));
    if (document.documentElement.dataset.theme === targetMode) {
      applyThemeToDocument(targetMode, tokens);
    }
  };

  /** 更新指定主题的有效色值，编辑当前主题时同步写入页面变量。 */
  const handleUpdateThemeToken = (
    targetMode: ThemeMode,
    key: ThemeTokenKey,
    value: string,
  ) => {
    updateThemeTokens(targetMode, {
      ...latestRequestedThemeRef.current.themes[targetMode],
      [key]: value.toLowerCase(),
    });
  };

  /** 恢复所选主题的默认令牌，并在该主题启用时更新页面。 */
  const handleResetTheme = (targetMode: ThemeMode) => {
    updateThemeTokens(targetMode, { ...DEFAULT_THEMES[targetMode] });
  };

  if (!authSession) {
    const isCustomSignalingUrl =
      Boolean(settings.signalingUrl.trim()) &&
      signalingWsUrl !== getDefaultSignalingWsUrl() &&
      signalingWsUrl !== DEFAULT_SIGNALING_WS_URL;
    return (
      <AuthView
        signalingUrl={signalingWsUrl}
        isCustomSignalingUrl={isCustomSignalingUrl}
        clientName={settings.clientName}
        deviceInfo={currentDeviceInfo}
        themeMode={themeState.mode}
        noticeMessage={authNotice}
        onToggleThemeMode={handleToggleThemeMode}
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
      hasActiveSession={hasActiveSession}
      immersiveSession={immersiveSession}
      themeMode={themeState.mode}
      onToggleThemeMode={handleToggleThemeMode}
      onLogout={handleLogout}
    >
      {activeTab === 'devices' && (
        <DevicesView
          user={authSession.user}
          signalingWsUrl={signalingWsUrl}
          hosts={hosts}
          clientDevices={clientDevices}
          currentDeviceId={currentDeviceInfo.device_id}
          localHostId={localHostId}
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
          canHostDesktop={platform.can_host_desktop}
          localHostEnv={localHostEnv}
          localHostStatus={localHostStatus}
          localHostBusy={localHostBusy}
          localHostError={localHostError}
          localHostSettings={localHostSettings}
          hostSecurityPrefs={hostSecurityPrefs}
          onChangeLocalHostSettings={setLocalHostSettings}
          onChangeHostSecurityPrefs={handleChangeHostSecurityPrefs}
          onToggleMinimizeToTray={handleToggleMinimizeToTray}
          onStartLocalHost={handleManualStartLocalHost}
          onStopLocalHost={handleStopLocalHost}
          onReprobeLocalHost={handleReprobeLocalHost}
          outboundHistory={outboundHistory}
          inboundHistory={inboundHistory}
          onClearOutboundHistory={() => {
            clearOutboundSessionHistory();
            setOutboundHistory([]);
          }}
          onClearInboundHistory={() => {
            clearInboundControlHistory();
            setInboundHistory([]);
          }}
        />
      )}

      {activeTab === 'session' && (
        <RemoteViewport
          host={activeHost}
          sessionState={sessionState}
          sessionController={sessionRef.current}
          mediaStream={mediaStream}
          autoLandscape={isMobileClient}
          mobileController={isMobileClient}
          slowNegotiationNotice={slowNegotiationNotice}
          stats={stats}
          remoteClipboardText={remoteClipboardText}
          remoteClipboardPayload={remoteClipboardPayload}
          remoteClipboardNotice={remoteClipboardNotice}
          defaultStreamConfig={{
            ...resolveDefaultStreamConfig(settings, isMobileClient),
            monitor_index: getRememberedMonitorIndex(activeHost?.host_id, activeHost?.monitors),
          }}
          allowHighFps={settings.allowHighFps}
          customBitrateKbps={settings.customBitrateKbps}
          migrationNotice={settings.streamConfigMigrationNotice ?? null}
          onDismissMigrationNotice={handleDismissMigrationNotice}
          onPersistStreamConfig={handlePersistStreamConfig}
          errorMessage={errorMessage}
          consentState={consentState}
          onGoDevices={() => setActiveTab('devices')}
          onDisconnect={handleDisconnect}
          onCancelConnect={handleCancelConnect}
          onRetryConnect={activeHost?.host_id || lastTargetHostId ? handleRetryConnect : undefined}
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

      {hostConsentRequest && (
        <div className="host-consent-backdrop" role="presentation">
          <div
            className="surface-card host-consent-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="host-consent-modal-title"
            data-testid="host-consent-modal"
          >
            <h2 id="host-consent-modal-title" className="card-title">
              {COPY.localHost.consentModalTitle}
            </h2>
            <p className="card-subtitle" style={{ marginBottom: 6 }}>
              {`${hostConsentRequest.client_name} 请求远程控制本机`}
            </p>
            <p className="field-hint" style={{ marginTop: 0 }}>
              {COPY.localHost.consentModalDesc(hostConsentRequest.client_name)}
            </p>
            <div className="host-consent-actions">
              <button
                type="button"
                className="btn btn-sm btn-primary"
                data-testid="host-consent-approve-btn"
                onClick={() => void handleHostConsentDecision('approve')}
              >
                {COPY.localHost.consentApprove}
              </button>
              <button
                type="button"
                className="btn btn-sm"
                data-testid="host-consent-trust-btn"
                onClick={() => void handleHostConsentDecision('approve_and_trust')}
              >
                {COPY.localHost.consentApproveAndTrust}
              </button>
              <button
                type="button"
                className="btn btn-sm btn-danger"
                data-testid="host-consent-reject-btn"
                onClick={() => void handleHostConsentDecision('reject')}
              >
                {COPY.localHost.consentReject}
              </button>
            </div>
          </div>
        </div>
      )}
    </AppShell>
  );
};
