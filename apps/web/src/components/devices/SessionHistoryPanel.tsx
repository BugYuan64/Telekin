/**
 * 设备中枢内的远控连接历史与本机受控记录面板（对标 UU RemoteAssistHistoryPanel）。
 */

import React, { useState } from 'react';
import { Clock, RotateCw, ShieldCheck, Trash2 } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { HostSummary } from '../../protocol/messages';
import {
  formatHistoryTimestamp,
  formatSessionDuration,
  type InboundControlRecord,
  type OutboundSessionOutcome,
  type OutboundSessionRecord,
} from './SessionHistory';

export interface SessionHistoryPanelProps {
  outbound: readonly OutboundSessionRecord[];
  inbound: readonly InboundControlRecord[];
  hostsById: ReadonlyMap<string, HostSummary>;
  showInboundTab?: boolean;
  signalingConnected: boolean;
  isConnecting: boolean;
  selfControllingHostId: string | null;
  onReconnect: (hostId: string) => void;
  onClearOutbound: () => void;
  onClearInbound: () => void;
}

const copy = COPY.devices;

function outcomeBadge(outcome: OutboundSessionOutcome): { label: string; tone: 'ok' | 'warn' | 'danger' } {
  if (outcome === 'failed') return { label: copy.historyOutcomeFailed, tone: 'danger' };
  if (outcome === 'rejected') return { label: copy.historyOutcomeRejected, tone: 'warn' };
  return { label: copy.historyOutcomeNormal, tone: 'ok' };
}

export const SessionHistoryPanel: React.FC<SessionHistoryPanelProps> = ({
  outbound,
  inbound,
  hostsById,
  showInboundTab = false,
  signalingConnected,
  isConnecting,
  selfControllingHostId,
  onReconnect,
  onClearOutbound,
  onClearInbound,
}) => {
  const [tab, setTab] = useState<'outbound' | 'inbound'>('outbound');
  const effectiveTab = showInboundTab ? tab : 'outbound';
  const activeCount = effectiveTab === 'outbound' ? outbound.length : inbound.length;

  return (
    <section className="surface-card session-history-panel" data-testid="session-history-panel">
      <div className="session-history-header">
        <div className="session-history-title-group">
          <Clock size={16} aria-hidden="true" />
          <h2 className="card-title" style={{ margin: 0 }}>{copy.historyToggle}</h2>
          {showInboundTab && (
            <div className="segmented" role="tablist" aria-label={copy.historyToggle}>
              <button
                type="button"
                role="tab"
                className="segmented-btn"
                aria-selected={effectiveTab === 'outbound'}
                data-selected={effectiveTab === 'outbound'}
                data-testid="history-tab-outbound"
                onClick={() => setTab('outbound')}
              >
                {copy.historyTabOutbound} ({outbound.length})
              </button>
              <button
                type="button"
                role="tab"
                className="segmented-btn"
                aria-selected={effectiveTab === 'inbound'}
                data-selected={effectiveTab === 'inbound'}
                data-testid="history-tab-inbound"
                onClick={() => setTab('inbound')}
              >
                {copy.historyTabInbound} ({inbound.length})
              </button>
            </div>
          )}
        </div>
        <button
          type="button"
          className="btn btn-sm"
          disabled={activeCount === 0}
          data-testid="history-clear-btn"
          onClick={effectiveTab === 'outbound' ? onClearOutbound : onClearInbound}
        >
          <Trash2 size={13} aria-hidden="true" />
          <span>{copy.historyClear}</span>
        </button>
      </div>

      {effectiveTab === 'outbound' ? (
        outbound.length === 0 ? (
          <p className="device-group-empty" style={{ margin: 0 }}>{copy.historyEmptyOutbound}</p>
        ) : (
          <div className="session-history-list">
            {outbound.map((record) => {
              const host = hostsById.get(record.hostId);
              const controlledBySelf = selfControllingHostId === record.hostId;
              const occupied = Boolean(host?.active_session && !controlledBySelf);
              const online = Boolean(host?.online);
              const canReconnect = online && !occupied && !controlledBySelf && signalingConnected && !isConnecting;
              const badge = outcomeBadge(record.outcome);
              return (
                <div
                  key={record.id}
                  className="session-history-row"
                  data-testid="history-outbound-row"
                >
                  <div className="session-history-info">
                    <div className="session-history-primary">
                      <strong>{host?.display_name ?? record.hostName}</strong>
                      <span className="pill" data-tone={badge.tone}>{badge.label}</span>
                      {record.icePath && record.icePath !== 'unknown' && (
                        <span className="pill" data-tone={record.icePath === 'relay' ? 'warn' : 'ok'}>
                          {COPY.icePath[record.icePath]}
                        </span>
                      )}
                    </div>
                    <div className="session-history-meta mono">
                      <span>{formatHistoryTimestamp(record.startedAtMs)}</span>
                      <span>·</span>
                      <span>{formatSessionDuration(record.durationSec)}</span>
                      <span>·</span>
                      <span>{record.hostId}</span>
                    </div>
                  </div>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={!canReconnect}
                    data-testid={`history-reconnect-${record.hostId}`}
                    onClick={() => onReconnect(record.hostId)}
                  >
                    <RotateCw size={13} aria-hidden="true" />
                    <span>{online ? copy.historyReconnect : copy.historyOffline}</span>
                  </button>
                </div>
              );
            })}
          </div>
        )
      ) : inbound.length === 0 ? (
        <p className="device-group-empty" style={{ margin: 0 }}>{copy.historyEmptyInbound}</p>
      ) : (
        <div className="session-history-list">
          {inbound.map((record) => (
            <div
              key={record.id}
              className="session-history-row"
              data-testid="history-inbound-row"
            >
              <div className="session-history-info">
                <div className="session-history-primary">
                  <ShieldCheck size={14} aria-hidden="true" />
                  <strong>{record.clientName}</strong>
                </div>
                <div className="session-history-meta mono">
                  <span>{formatHistoryTimestamp(record.startedAtMs)}</span>
                  <span>·</span>
                  <span>{formatSessionDuration(record.durationSec)}</span>
                </div>
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
};
