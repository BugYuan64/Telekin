import React, { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { ChevronDown, ChevronRight, Clock, Copy, History, Info, Lock, Plus, RefreshCw, Search, ShieldAlert, Star, X } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { LocalHostEnvInfo, LocalHostStatusSnapshot } from '../../desktop/tauriBridge';
import {
  createDefaultLocalHostSettings,
  loadFavoriteHostIds,
  loadRecentHostIds,
  saveFavoriteHostIds,
  type ClientDeviceSummary,
  type DeviceKind,
  type DeviceOs,
  type HostSecurityPrefs,
  type HostSummary,
  type LocalHostSettings,
  type UserProfile,
} from '../../protocol/messages';
import { DeviceOsIcon } from './DeviceIcons';
import { LocalHostPanel } from './LocalHostPanel';
import {
  formatElapsedClock,
  type InboundControlRecord,
  type OutboundSessionRecord,
} from './SessionHistory';
import { SessionHistoryPanel } from './SessionHistoryPanel';

export interface DevicesViewProps {
  user: UserProfile;
  signalingWsUrl: string;
  hosts: HostSummary[];
  clientDevices: ClientDeviceSummary[];
  currentDeviceId: string;
  localHostId: string | null;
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
  onUnbind: (id: string) => void;
  canHostDesktop?: boolean;
  localHostEnv?: LocalHostEnvInfo | null;
  localHostStatus?: LocalHostStatusSnapshot | null;
  localHostBusy?: React.ComponentProps<typeof LocalHostPanel>['busy'];
  localHostError?: string | null;
  localHostSettings?: LocalHostSettings;
  hostSecurityPrefs?: HostSecurityPrefs;
  onChangeLocalHostSettings?: (settings: LocalHostSettings) => void;
  onChangeHostSecurityPrefs?: (prefs: HostSecurityPrefs) => void;
  onToggleMinimizeToTray?: (checked: boolean) => void;
  onStartLocalHost?: () => void;
  onStopLocalHost?: () => void;
  onReprobeLocalHost?: () => void;
  outboundHistory?: readonly OutboundSessionRecord[];
  inboundHistory?: readonly InboundControlRecord[];
  onClearOutboundHistory?: () => void;
  onClearInboundHistory?: () => void;
}

const copy = COPY.devices;
const osNames: Record<DeviceOs, string> = {
  windows: 'Windows', macos: 'macOS', linux: 'Linux', android: 'Android', ios: 'iOS', web: 'Web',
};

type DeviceSelection = { type: 'local' } | { type: 'host' | 'client'; id: string };
type StatusTone = 'ok' | 'warn' | 'accent' | 'danger';
type RowStatus = { label: string; tone?: StatusTone };

function hostRowStatus(online: boolean, controlled: boolean, occupied: boolean): RowStatus {
  if (controlled) return { label: copy.controllingShort, tone: 'accent' };
  if (occupied) return { label: copy.occupiedShort, tone: 'warn' };
  return online ? { label: copy.onlineShort, tone: 'ok' } : { label: copy.offlineShort };
}

function DeviceGroup({ title, count, empty, children }: {
  title: string; count: number; empty: string; children: React.ReactNode;
}) {
  const [expanded, setExpanded] = useState(true);
  const listId = useId();
  const Chevron = expanded ? ChevronDown : ChevronRight;
  return (
    <section className="device-group">
      <h2>
        <button type="button" className="device-group-toggle" aria-expanded={expanded} aria-controls={listId}
          onClick={() => setExpanded((open) => !open)}>
          <Chevron size={17} aria-hidden="true" />
          <span>{title} <span className="device-group-count">{count}</span></span>
        </button>
      </h2>
      <div id={listId} className="device-group-list" hidden={!expanded}>
        {count === 0 ? <p className="device-group-empty">{empty}</p> : children}
      </div>
    </section>
  );
}

function DeviceRow({ id, type, name, os, kind, current, online, status, onInfo, onConnect, actions }: {
  id: string;
  type: 'host' | 'client';
  name: string;
  os: DeviceOs;
  kind: DeviceKind;
  current: boolean;
  online: boolean;
  status?: RowStatus;
  onInfo: () => void;
  onConnect?: () => void;
  actions?: React.ReactNode;
}) {
  const Main = onConnect ? 'button' : 'div';
  const infoLabel = copy.deviceInfoAria(name);
  const statusLabel = status?.label ?? (online ? copy.onlineShort : copy.offlineShort);
  return (
    <article className="device-row" data-testid={`${type === 'host' ? 'host' : 'client-device'}-card-${id}`}>
      <Main className="device-row-main" type={onConnect ? 'button' : undefined} onClick={onConnect}
        aria-label={onConnect ? `${copy.connectAction} ${name}` : undefined}>
        <DeviceOsIcon os={os} kind={kind} offline={!online} />
        <span className="device-row-identity">
          <span className="device-row-name" title={name}>{name}</span>
          {current && <span className="local-machine-tag">{copy.thisMachineBadge}</span>}
          <span className="device-row-status" title={statusLabel}
            aria-label={status ? undefined : statusLabel} role={status ? undefined : 'img'}
            data-testid={type === 'host' ? `host-status-${id}` : undefined}>
            <span className="status-dot" data-tone={status ? status.tone : online ? 'ok' : undefined} aria-hidden="true" />
            {status?.label}
          </span>
        </span>
      </Main>
      {actions && <div className="device-row-actions">{actions}</div>}
      <button type="button" className="device-info-btn" aria-label={infoLabel} title={infoLabel}
        onClick={onInfo} data-testid={`device-info-${id}`}>
        <Info size={19} aria-hidden="true" />
      </button>
    </article>
  );
}

function DeviceDrawer({ name, onClose, children }: {
  name: string; onClose: () => void; children: React.ReactNode;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const titleId = useId();

  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    dialog.showModal();
    closeRef.current?.focus();
    return () => dialog.close();
  }, []);

  return (
    <dialog className="device-drawer-backdrop" ref={dialogRef} aria-labelledby={titleId}
      onClick={(event) => { if (event.target === event.currentTarget) onClose(); }}
      onCancel={(event) => { event.preventDefault(); onClose(); }}>
      <section className="device-drawer-panel">
        <header className="device-drawer-header">
          <div>
            <p>{copy.deviceDetailsTitle}</p>
            <h2 id={titleId}>{name}</h2>
          </div>
          <button type="button" className="device-info-btn" ref={closeRef} onClick={onClose}
            title={copy.closeDrawer} aria-label={copy.closeDrawer}>
            <X size={20} aria-hidden="true" />
          </button>
        </header>
        <div className="device-drawer-content">{children}</div>
      </section>
    </dialog>
  );
}

export const DevicesView: React.FC<DevicesViewProps> = ({
  user, signalingWsUrl, hosts, clientDevices, currentDeviceId, localHostId, selfControllingHostId,
  accountActiveHostId, pendingSwitchHostId, signalingConnected, isConnecting, errorMessage,
  onRefresh, onConnect, onCancelSwitch, onEnterSession, onDisconnectActive, onUnbind,
  canHostDesktop, localHostEnv, localHostStatus, localHostBusy, localHostError, localHostSettings,
  hostSecurityPrefs, onChangeLocalHostSettings, onChangeHostSecurityPrefs, onToggleMinimizeToTray,
  onStartLocalHost, onStopLocalHost, onReprobeLocalHost,
  outboundHistory = [], inboundHistory = [], onClearOutboundHistory, onClearInboundHistory,
}) => {
  const [showBindGuide, setShowBindGuide] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
  const [deviceFilter, setDeviceFilter] = useState<'all' | 'favorites' | 'online'>('all');
  const [searchQuery, setSearchQuery] = useState('');
  const [controlledElapsedSec, setControlledElapsedSec] = useState(0);
  const controlledStartedAtRef = useRef<number | null>(null);
  const [copyStatus, setCopyStatus] = useState<'copied' | 'failed' | null>(null);
  const [favoriteHostIds, setFavoriteHostIds] = useState<string[]>(() => loadFavoriteHostIds());
  const copyAttempt = useRef(0);
  const copyFeedbackTimer = useRef<number | null>(null);
  const [selection, setSelection] = useState<DeviceSelection | null>(null);
  const bindGuideId = useId();
  const recentHostIds = loadRecentHostIds();
  const favoriteSet = new Set(favoriteHostIds);

  useEffect(() => {
    if (localHostStatus?.lifecycle !== 'controlling') {
      controlledStartedAtRef.current = null;
      setControlledElapsedSec(0);
      return;
    }
    if (controlledStartedAtRef.current === null) {
      controlledStartedAtRef.current = Date.now();
    }
    const tick = () => {
      if (controlledStartedAtRef.current === null) return;
      setControlledElapsedSec(Math.max(0, Math.floor((Date.now() - controlledStartedAtRef.current) / 1000)));
    };
    tick();
    const timer = window.setInterval(tick, 1000);
    return () => window.clearInterval(timer);
  }, [localHostStatus?.lifecycle, localHostStatus?.active_client_name]);

  const toggleFavoriteHost = (hostId: string) => {
    setFavoriteHostIds((current) => {
      const next = current.includes(hostId)
        ? current.filter((id) => id !== hostId)
        : [hostId, ...current];
      saveFavoriteHostIds(next);
      return next;
    });
  };

  useEffect(() => () => {
    copyAttempt.current += 1;
    if (copyFeedbackTimer.current !== null) window.clearTimeout(copyFeedbackTimer.current);
  }, []);

  const bindCommand = `telekin-host.exe --signaling-url ${signalingWsUrl} --email ${user.email} --password ${copy.passwordPlaceholderArg}`;
  const handleCopyCommand = async () => {
    const attempt = ++copyAttempt.current;
    let status: 'copied' | 'failed' = 'failed';
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(bindCommand);
        status = 'copied';
      }
    } catch {
      // Keep the command selectable when clipboard access is unavailable.
    }
    if (attempt !== copyAttempt.current) return;
    if (copyFeedbackTimer.current !== null) window.clearTimeout(copyFeedbackTimer.current);
    setCopyStatus(status);
    copyFeedbackTimer.current = window.setTimeout(() => {
      setCopyStatus(null);
      copyFeedbackTimer.current = null;
    }, status === 'failed' ? 3000 : 2000);
  };

  const hostById = new Map(hosts.map((host) => [host.host_id, host]));
  const clientById = new Map(clientDevices.map((device) => [device.device_id, device]));
  const currentClient = clientById.get(currentDeviceId);
  const effectiveLocalId = canHostDesktop
    ? (localHostId || localHostStatus?.host_id || localHostSettings?.hostId || localHostEnv?.default_host_id
      || currentClient?.linked_host_id || currentDeviceId)
    : null;
  const localHost = effectiveLocalId ? hostById.get(effectiveLocalId) : undefined;
  const localName = localHostStatus?.display_name || localHostSettings?.displayName || localHostEnv?.default_display_name
    || localHost?.display_name || currentClient?.display_name || 'Windows 电脑';
  const localLifecycle = localHostStatus?.lifecycle;
  const localOnline = localLifecycle ? localLifecycle === 'online' || localLifecycle === 'controlling' : Boolean(localHost?.online);
  const localError = localHostError || localHostStatus?.last_error;
  const missingFfmpeg = localHostEnv?.ffmpeg_available === false;
  const localConnecting = localLifecycle === 'connecting' || localHostBusy === 'starting';
  let localRowStatus: RowStatus = { label: copy.pausedShort };
  if (localLifecycle === 'controlling' || (!localLifecycle && localHost?.active_session)) {
    localRowStatus = { label: copy.controllingShort, tone: 'accent' };
  } else if (localOnline) {
    localRowStatus = { label: copy.onlineShort, tone: 'ok' };
  } else if (localConnecting) {
    localRowStatus = { label: copy.connectingShort, tone: 'warn' };
  } else if (localError || missingFfmpeg || localLifecycle === 'error') {
    localRowStatus = { label: copy.offlineShort, tone: 'danger' };
  }
  const localActionLabel = localRowStatus.tone === 'ok' ? '在线待控'
    : localRowStatus.tone === 'warn' ? COPY.localHost.statusConnecting : localRowStatus.label;

  const clients = [...clientById.values()];
  const desktopClients = clients.filter((device) => device.device_kind === 'desktop'
    && (!device.linked_host_id || (!hostById.has(device.linked_host_id) && device.linked_host_id !== effectiveLocalId))
    && !(effectiveLocalId && (device.device_id === currentDeviceId || device.device_id === effectiveLocalId)));
  const mobileClients = clients.filter((device) => device.device_kind === 'mobile' || device.device_kind === 'tablet')
    .sort((a, b) => Number(b.device_id === currentDeviceId) - Number(a.device_id === currentDeviceId)
      || Number(b.online) - Number(a.online) || b.last_seen_ms - a.last_seen_ms);

  const renderClient = (device: ClientDeviceSummary) => (
    <DeviceRow key={device.device_id} id={device.device_id} type="client" name={device.display_name}
      os={device.os} kind={device.device_kind} online={device.online} current={device.device_id === currentDeviceId}
      onInfo={() => setSelection({ type: 'client', id: device.device_id })} />
  );

  const computers = [...hostById.values()].filter((host) => host.host_id !== effectiveLocalId).map((host) => {
    const id = host.host_id;
    const controlled = selfControllingHostId === id;
    const occupied = host.active_session && !controlled;
    const canConnect = host.online && !controlled && !occupied;
    const connect = () => onConnect(id, false);
    const connectDisabled = !signalingConnected || isConnecting;
    const isFavorite = favoriteSet.has(id);
    const favoriteButton = (
      <button
        type="button"
        className="device-favorite-btn"
        data-favorited={isFavorite ? 'true' : 'false'}
        aria-pressed={isFavorite}
        aria-label={isFavorite ? copy.favoriteRemoveAria(host.display_name) : copy.favoriteAddAria(host.display_name)}
        title={isFavorite ? copy.favoriteRemoveAria(host.display_name) : copy.favoriteAddAria(host.display_name)}
        data-testid={`favorite-host-${id}`}
        onClick={() => toggleFavoriteHost(id)}
      >
        <Star size={16} fill={isFavorite ? 'currentColor' : 'none'} aria-hidden="true" />
      </button>
    );
    let primaryAction: React.ReactNode;
    if (controlled) {
      primaryAction = (
        <>
          <button type="button" className="btn btn-sm btn-primary" onClick={onEnterSession} data-testid={`enter-host-${id}`}>
            {copy.enterViewportAction}
          </button>
          <button type="button" className="btn btn-sm btn-danger" onClick={onDisconnectActive} data-testid={`disconnect-host-${id}`}>
            {copy.disconnectAction}
          </button>
        </>
      );
    } else if (occupied) {
      primaryAction = <span className="pill" title={copy.occupiedButton} data-testid={`occupied-host-${id}`}><Lock size={13} aria-hidden="true" />{copy.occupiedShort}</span>;
    } else if (canConnect) {
      primaryAction = (
        <button type="button" className="btn btn-sm btn-primary" onClick={connect} disabled={connectDisabled} data-testid={`connect-host-${id}`}>
          {isConnecting ? copy.connectingAction : copy.connectAction}
        </button>
      );
    }
    const actions = (
      <>
        {favoriteButton}
        {primaryAction}
      </>
    );
    return {
      key: `host-${id}`, id, name: host.display_name, online: host.online, current: false, favorite: isFavorite,
      row: <DeviceRow id={id} type="host" name={host.display_name} os="windows" kind="desktop"
        online={host.online} current={false} status={hostRowStatus(host.online, controlled, occupied)}
        onInfo={() => setSelection({ type: 'host', id })} onConnect={canConnect && !connectDisabled ? connect : undefined} actions={actions} />,
    };
  });

  if (effectiveLocalId) {
    const openLocal = () => setSelection({ type: 'local' });
    computers.unshift({
      key: 'local', id: effectiveLocalId, name: localName, online: localOnline, current: true, favorite: false,
      row: <DeviceRow id={effectiveLocalId} type="host" name={localName} os="windows" kind="desktop"
        online={localOnline || localConnecting} current status={localRowStatus} onInfo={openLocal}
        actions={<button type="button" className="pill device-local-action" data-tone={localRowStatus.tone}
          onClick={openLocal} data-testid={`self-host-${effectiveLocalId}`}>{localActionLabel}</button>} />,
    });
  }
  for (const device of desktopClients) {
    computers.push({ key: `client-${device.device_id}`, id: device.device_id, name: device.display_name,
      online: device.online, current: device.device_id === currentDeviceId, favorite: false, row: renderClient(device) });
  }
  computers.sort((a, b) =>
    Number(b.online) - Number(a.online)
    || Number(b.current) - Number(a.current)
    || Number(b.favorite) - Number(a.favorite));

  const normalizedQuery = searchQuery.trim().toLowerCase();
  const hasActiveFilter = deviceFilter !== 'all' || normalizedQuery.length > 0;
  const matchesSearch = (name: string, id: string) =>
    !normalizedQuery || name.toLowerCase().includes(normalizedQuery) || id.toLowerCase().includes(normalizedQuery);
  const filteredComputers = computers.filter((item) => {
    if (deviceFilter === 'favorites' && !item.favorite) return false;
    if (deviceFilter === 'online' && !item.online) return false;
    return matchesSearch(item.name, item.id);
  });
  const filteredMobileClients = mobileClients.filter((device) => {
    if (deviceFilter === 'favorites') return false;
    if (deviceFilter === 'online' && !device.online) return false;
    return matchesSearch(device.display_name, device.device_id);
  });
  const totalUnfilteredDevices = computers.length + mobileClients.length;
  const totalFilteredDevices = filteredComputers.length + filteredMobileClients.length;
  const historyTotalCount = outboundHistory.length + (canHostDesktop ? inboundHistory.length : 0);

  const recentHosts = recentHostIds
    .map((id) => hostById.get(id))
    .filter((host): host is HostSummary => Boolean(host && host.host_id !== effectiveLocalId));

  const selectedHost = selection?.type === 'host' ? hostById.get(selection.id) : undefined;
  const selectedClient = selection?.type === 'client' ? clientById.get(selection.id) : undefined;
  const selectedLocal = selection?.type === 'local' && Boolean(effectiveLocalId);
  const selectedName = selectedLocal ? localName : selectedHost?.display_name ?? selectedClient?.display_name;
  const selectedHostOccupied = Boolean(selectedHost?.active_session && selectedHost.host_id !== selfControllingHostId);
  const selectedClientCurrent = selectedClient?.device_id === currentDeviceId;
  const closeDrawer = () => setSelection(null);
  const remove = (id: string) => {
    closeDrawer();
    onUnbind(id);
  };
  const bindLabel = showBindGuide ? copy.bindGuideClose : canHostDesktop ? copy.bindGuideOtherToggle : copy.bindGuideToggle;

  return (
    <div className="page-container devices-directory">
      <header className="devices-header">
        <h1>{copy.allDevicesTitle}</h1>
        <div className="devices-header-actions">
          <button
            type="button"
            className={`device-info-btn${showHistory ? ' is-active' : ''}`}
            aria-label={showHistory ? copy.historyClose : copy.historyToggle}
            title={showHistory ? copy.historyClose : copy.historyToggle}
            aria-expanded={showHistory}
            data-testid="toggle-history-btn"
            onClick={() => setShowHistory((open) => !open)}
          >
            <History size={18} aria-hidden="true" />
            {historyTotalCount > 0 && <span className="sr-only">{historyTotalCount}</span>}
          </button>
          <button type="button" className="device-info-btn" onClick={onRefresh} disabled={!signalingConnected}
            aria-label={copy.refresh} title={copy.refresh}>
            <RefreshCw size={18} aria-hidden="true" />
          </button>
          <button type="button" className="device-info-btn" aria-label={bindLabel} title={bindLabel}
            aria-expanded={showBindGuide} aria-controls={showBindGuide ? bindGuideId : undefined}
            onClick={() => setShowBindGuide((open) => !open)} data-testid="toggle-bind-guide-btn">
            {showBindGuide ? <X size={19} aria-hidden="true" /> : <Plus size={20} aria-hidden="true" />}
          </button>
        </div>
      </header>

      <div className="devices-toolbar" data-testid="devices-toolbar">
        <div className="segmented" role="group" aria-label={copy.allDevicesTitle}>
          <button
            type="button"
            className="segmented-btn"
            data-selected={deviceFilter === 'all'}
            aria-pressed={deviceFilter === 'all'}
            data-testid="devices-filter-all"
            onClick={() => setDeviceFilter('all')}
          >
            {copy.filterAll}
          </button>
          <button
            type="button"
            className="segmented-btn"
            data-selected={deviceFilter === 'favorites'}
            aria-pressed={deviceFilter === 'favorites'}
            data-testid="devices-filter-favorites"
            onClick={() => setDeviceFilter('favorites')}
          >
            {copy.filterFavorites} ({favoriteHostIds.filter((id) => hostById.has(id)).length})
          </button>
          <button
            type="button"
            className="segmented-btn"
            data-selected={deviceFilter === 'online'}
            aria-pressed={deviceFilter === 'online'}
            data-testid="devices-filter-online"
            onClick={() => setDeviceFilter('online')}
          >
            {copy.filterOnline}
          </button>
        </div>
        <div className="devices-search-wrap">
          <Search size={14} className="devices-search-icon" aria-hidden="true" />
          <input
            type="search"
            className="input devices-search-input"
            value={searchQuery}
            placeholder={copy.searchPlaceholder}
            aria-label={copy.searchPlaceholder}
            data-testid="devices-search-input"
            onChange={(event) => setSearchQuery(event.currentTarget.value)}
          />
          {searchQuery && (
            <button
              type="button"
              className="devices-search-clear"
              aria-label={copy.searchClearAria}
              onClick={() => setSearchQuery('')}
            >
              <X size={13} aria-hidden="true" />
            </button>
          )}
        </div>
      </div>

      {localHostStatus?.lifecycle === 'controlling' && (
        <div
          className="alert-banner host-controlled-banner devices-alert"
          role="status"
          data-testid="host-being-controlled-banner"
        >
          <span className="host-controlled-banner-text">
            <ShieldAlert size={16} aria-hidden="true" />
            <strong>
              {COPY.localHost.beingControlledBanner(
                localHostStatus.active_client_name || copy.otherControllerFallback,
              )}
            </strong>
            <span className="pill mono" data-tone="accent" data-testid="host-controlled-elapsed">
              {copy.controlledDurationPrefix} {formatElapsedClock(controlledElapsedSec)}
            </span>
          </span>
          <div className="device-row-actions">
            {effectiveLocalId && (
              <button
                type="button"
                className="btn btn-sm"
                data-testid="host-controlled-manage-btn"
                onClick={() => setSelection({ type: 'local' })}
              >
                {copy.controlledManageBtn}
              </button>
            )}
            {onStopLocalHost && (
              <button
                type="button"
                className="btn btn-sm btn-danger"
                disabled={localHostBusy === 'stopping'}
                onClick={onStopLocalHost}
                data-testid="host-controlled-disconnect-btn"
              >
                {COPY.localHost.disconnectControllerBtn}
              </button>
            )}
          </div>
        </div>
      )}

      {showHistory && (
        <SessionHistoryPanel
          outbound={outboundHistory}
          inbound={inboundHistory}
          hostsById={hostById}
          showInboundTab={Boolean(canHostDesktop)}
          signalingConnected={signalingConnected}
          isConnecting={isConnecting}
          selfControllingHostId={selfControllingHostId}
          onReconnect={(hostId) => onConnect(hostId, false)}
          onClearOutbound={() => onClearOutboundHistory?.()}
          onClearInbound={() => onClearInboundHistory?.()}
        />
      )}

      {errorMessage && <div className="alert-banner devices-alert" data-tone="danger" role="alert" data-testid="devices-error-banner">{errorMessage}</div>}
      {canHostDesktop && (localError || missingFfmpeg) && (
        <div className="alert-banner devices-alert" data-tone={localError ? 'danger' : 'warn'} role="alert"
          data-testid="local-host-alert-banner">
          {localError || <span><strong>{COPY.localHost.ffmpegMissingTitle}。</strong>{COPY.localHost.ffmpegMissingHint}</span>}
        </div>
      )}
      {pendingSwitchHostId && (
        <div className="alert-banner devices-alert" data-tone="warn" data-testid="single-control-switch-banner">
          <span>
            <strong>{copy.singleControlTitle} </strong>{copy.singleControlSwitchPrefix}{' '}
            <code className="mono">{selfControllingHostId ?? accountActiveHostId ?? copy.currentDeviceFallback}</code>
            {copy.singleControlSwitchMid}{' '}
            <code className="mono">{pendingSwitchHostId}</code>{copy.singleControlSwitchSuffix}
          </span>
          <div className="device-row-actions">
            <button type="button" className="btn btn-sm btn-primary" disabled={!signalingConnected || isConnecting}
              onClick={() => onConnect(pendingSwitchHostId, true)} data-testid="confirm-switch-host-btn">
              {copy.singleControlConfirm}
            </button>
            <button type="button" className="btn btn-sm" onClick={onCancelSwitch}>{copy.cancelAction}</button>
          </div>
        </div>
      )}
      {showBindGuide && (
        <section className="surface-card bind-guide-panel" id={bindGuideId}>
          <div className="bind-guide-header">
            <h2 className="card-title">{copy.bindGuideTitle}</h2>
            <button type="button" className="btn btn-sm" onClick={handleCopyCommand}>
              <Copy size={14} aria-hidden="true" />{copyStatus === 'copied' ? copy.copiedCommand : copy.copyCommand}
            </button>
          </div>
          <p className="card-subtitle">{copy.bindGuideDesc}</p>
          {copyStatus === 'failed' && <div className="alert-banner" data-tone="warn" role="status">{copy.copyCommandFailed}</div>}
          <pre className="code-block mono">{bindCommand}</pre>
        </section>
      )}

      {recentHosts.length > 0 && (
        <section className="recent-hosts-strip" aria-label={copy.recentQuickLaunch} data-testid="recent-hosts-strip">
          <span className="recent-hosts-label">
            <Clock size={14} aria-hidden="true" />
            <span>{copy.recentQuickLaunch}</span>
          </span>
          <div className="recent-hosts-chips">
            {recentHosts.map((host) => {
              const controlled = selfControllingHostId === host.host_id;
              const occupied = host.active_session && !controlled;
              const canQuickConnect = host.online && !controlled && !occupied && signalingConnected && !isConnecting;
              return (
                <button
                  key={host.host_id}
                  type="button"
                  className="btn btn-sm recent-host-chip"
                  disabled={!controlled && !canQuickConnect}
                  data-testid={`recent-host-${host.host_id}`}
                  onClick={() => (controlled ? onEnterSession() : onConnect(host.host_id, false))}
                >
                  <span
                    className="status-dot"
                    data-tone={controlled ? 'accent' : host.online ? 'ok' : undefined}
                    aria-hidden="true"
                  />
                  <span>{host.display_name}</span>
                </button>
              );
            })}
          </div>
        </section>
      )}

      {hasActiveFilter && totalUnfilteredDevices > 0 && totalFilteredDevices === 0 ? (
        <section className="surface-card devices-empty-filtered" data-testid="devices-empty-filtered">
          <p style={{ margin: 0 }}>{copy.emptyFiltered}</p>
          <button
            type="button"
            className="btn btn-sm btn-primary"
            data-testid="devices-reset-filter-btn"
            onClick={() => {
              setDeviceFilter('all');
              setSearchQuery('');
            }}
          >
            {copy.resetFilterAction}
          </button>
        </section>
      ) : (
        <>
          <DeviceGroup title={copy.groupComputers} count={filteredComputers.length} empty={copy.emptyComputers}>
            {filteredComputers.map(({ key, row }) => <React.Fragment key={key}>{row}</React.Fragment>)}
          </DeviceGroup>
          {(!hasActiveFilter || filteredMobileClients.length > 0) && (
            <DeviceGroup title={copy.groupMobileTablet} count={filteredMobileClients.length} empty={copy.emptyMobiles}>
              {filteredMobileClients.map(renderClient)}
            </DeviceGroup>
          )}
        </>
      )}

      {selectedName !== undefined && (
        <DeviceDrawer name={selectedName} onClose={closeDrawer}>
          {selectedLocal && (
            <LocalHostPanel
              embedded
              env={localHostEnv}
              status={localHostStatus}
              busy={localHostBusy}
              errorMessage={localHostError}
              settings={localHostSettings ?? createDefaultLocalHostSettings()}
              securityPrefs={hostSecurityPrefs}
              onChangeSettings={onChangeLocalHostSettings}
              onChangeSecurityPrefs={onChangeHostSecurityPrefs}
              onToggleMinimizeToTray={onToggleMinimizeToTray}
              onStart={onStartLocalHost}
              onStop={onStopLocalHost}
              onReprobe={onReprobeLocalHost}
            />
          )}
          {selectedHost && (
            <>
              <dl className="device-detail-list">
                <dt>{copy.deviceIdLabel}</dt><dd className="mono">{selectedHost.host_id}</dd>
                <dt>{copy.deviceStatusLabel}</dt><dd>{selectedHost.online ? copy.onlineShort : copy.offlineShort}</dd>
                <dt>{copy.deviceMonitorsLabel}</dt>
                <dd>{selectedHost.monitors.length ? (
                  <ul>{selectedHost.monitors.map((monitor) => (
                    <li key={monitor.index}>{monitor.name} · {monitor.width}×{monitor.height}</li>
                  ))}</ul>
                ) : '—'}</dd>
                <dt>{copy.deviceCapsLabel}</dt>
                <dd>{[selectedHost.capabilities.audio ? copy.audioCap : null,
                  selectedHost.capabilities.clipboard ? copy.clipboardCap : null].filter(Boolean).join(' · ') || '—'}</dd>
              </dl>
              {selectedHostOccupied && (
                <p className="device-detail-note" data-testid={`host-occupied-note-${selectedHost.host_id}`}>
                  {copy.occupiedByPrefix} {selectedHost.active_client_name || copy.otherControllerFallback} {copy.occupiedBySuffix}
                </p>
              )}
              <button type="button" className="btn btn-danger" disabled={selectedHostOccupied}
                onClick={() => remove(selectedHost.host_id)} data-testid={`unbind-host-${selectedHost.host_id}`}>解绑设备</button>
            </>
          )}
          {selectedClient && (
            <>
              <dl className="device-detail-list">
                <dt>{copy.deviceOsLabel}</dt><dd>{osNames[selectedClient.os]}</dd>
                <dt>{copy.deviceIdLabel}</dt><dd className="mono">{selectedClient.device_id}</dd>
                <dt>{copy.deviceStatusLabel}</dt><dd>{selectedClient.online ? copy.onlineShort : copy.offlineShort}</dd>
              </dl>
              {selectedClientCurrent && (
                <p className="device-detail-note">
                  {selectedClient.device_kind === 'desktop' ? '当前正在使用此设备登录账号。' : copy.currentMobileHint}
                </p>
              )}
              <button type="button" className="btn btn-danger" disabled={selectedClientCurrent}
                onClick={() => remove(selectedClient.device_id)} data-testid={`unbind-device-${selectedClient.device_id}`}>
                {copy.removeDeviceAction}
              </button>
            </>
          )}
        </DeviceDrawer>
      )}
    </div>
  );
};
