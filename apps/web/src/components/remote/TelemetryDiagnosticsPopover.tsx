/**
 * HUD 遥测胶囊展开的实时链路与管线诊断浮卡。
 *
 * 集中呈现端到端 RTT、渲染/编码帧率、分辨率、码率、累计丢包、ICE 穿透路径、
 * 主机显卡、采集直通格式（D3D11 GPU NV12 / BGRA / GDI）与键鼠注入后端，并支持一键复制诊断摘要。
 */

import React, { useEffect, useState } from 'react';
import { Activity, Check, Copy, X } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { HostFeatureState, MediaTransportMode } from '../../protocol/messages';
import type { ConnectionStats } from '../../rtc/remoteSession';

export interface TelemetryDiagnosticsPopoverProps {
  open: boolean;
  stats: ConnectionStats | null;
  hostFeatureState?: HostFeatureState | null;
  transportMode?: MediaTransportMode;
  webCodecsFps?: number;
  onClose: () => void;
}

function formatCaptureLabel(format?: string | null): string {
  if (!format) return '--';
  const normalized = format.toLowerCase();
  if (normalized === 'nv12_gpu') return COPY.remote.captureFormatNv12Gpu;
  if (normalized === 'bgra' || normalized === 'dxgi_bgra') return COPY.remote.captureFormatBgra;
  if (normalized === 'gdi') return COPY.remote.captureFormatGdi;
  return format;
}

function formatInputBackendLabel(backend?: string | null): string {
  if (!backend) return '--';
  const normalized = backend.toLowerCase();
  if (normalized === 'virtual_hid') return COPY.remote.inputBackendVhid;
  if (normalized === 'send_input' || normalized === 'win32_send_input') return COPY.remote.inputBackendSendInput;
  return backend;
}

function formatActiveCodecSummary(hostFeatureState?: HostFeatureState | null, stats?: ConnectionStats | null): string {
  const codec = hostFeatureState?.active_codec?.toUpperCase() ?? 'H264';
  const chroma = hostFeatureState?.active_chroma === 'yuv444' ? '4:4:4' : '4:2:0';
  const depth = hostFeatureState?.active_color_depth === 'bit10_hdr10' ? 'HDR10' : '8-bit';
  const encoder = stats?.hostTelemetry?.encoder;
  return encoder ? `${codec} ${chroma} ${depth} (${encoder})` : `${codec} ${chroma} ${depth}`;
}

/** 生成用于剪贴板复制或问题反馈的纯文本实时链路诊断报告。 */
export function buildDiagnosticsSummaryText({
  stats,
  hostFeatureState,
  transportMode,
  webCodecsFps,
}: Omit<TelemetryDiagnosticsPopoverProps, 'open' | 'onClose'>): string {
  const icePath = stats?.icePath ?? 'unknown';
  const renderFps =
    transportMode === 'webcodecs_dc'
      ? webCodecsFps || Math.round(stats?.hostTelemetry?.encode_fps ?? 0)
      : stats?.videoFps ?? 0;
  const encodeFps = stats?.hostTelemetry?.encode_fps != null ? Math.round(stats.hostTelemetry.encode_fps) : null;
  const bitrate =
    transportMode === 'webcodecs_dc' && (stats?.bitrateKbps ?? 0) === 0
      ? (stats?.hostTelemetry?.bitrate_kbps ?? 0)
      : (stats?.bitrateKbps ?? 0);
  const width = stats?.videoWidth || stats?.hostTelemetry?.width || 0;
  const height = stats?.videoHeight || stats?.hostTelemetry?.height || 0;

  return [
    `[Telekin 链路诊断]`,
    `${COPY.remote.diagnosticsRtt}: ${stats?.rttMs != null ? `${stats.rttMs} ms` : '--'}`,
    `${COPY.remote.diagnosticsFps}: ${renderFps} FPS${encodeFps != null ? ` / 编码 ${encodeFps} FPS` : ''}`,
    `${COPY.remote.diagnosticsResolution}: ${width}x${height}`,
    `${COPY.remote.diagnosticsBitrate}: ${bitrate} kbps`,
    `${COPY.remote.diagnosticsPacketLoss}: ${stats?.packetsLost ?? 0}`,
    `${COPY.remote.diagnosticsIcePath}: ${COPY.icePath[icePath]}`,
    `${COPY.remote.diagnosticsCodec}: ${formatActiveCodecSummary(hostFeatureState, stats)}`,
    `${COPY.remote.diagnosticsCapture}: ${formatCaptureLabel(hostFeatureState?.capture_pixel_format)}`,
    `${COPY.remote.diagnosticsGpu}: ${hostFeatureState?.gpu_adapter ?? '--'}`,
    `${COPY.remote.diagnosticsInput}: ${formatInputBackendLabel(hostFeatureState?.input_backend)}`,
  ].join('\n');
}

export const TelemetryDiagnosticsPopover: React.FC<TelemetryDiagnosticsPopoverProps> = ({
  open,
  stats,
  hostFeatureState,
  transportMode,
  webCodecsFps,
  onClose,
}) => {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!open) setCopied(false);
  }, [open]);

  if (!open) return null;

  const icePath = stats?.icePath ?? 'unknown';
  const renderFps =
    transportMode === 'webcodecs_dc'
      ? webCodecsFps || Math.round(stats?.hostTelemetry?.encode_fps ?? 0)
      : stats?.videoFps ?? 0;
  const encodeFps = stats?.hostTelemetry?.encode_fps != null ? Math.round(stats.hostTelemetry.encode_fps) : null;
  const bitrate =
    transportMode === 'webcodecs_dc' && (stats?.bitrateKbps ?? 0) === 0
      ? (stats?.hostTelemetry?.bitrate_kbps ?? 0)
      : (stats?.bitrateKbps ?? 0);
  const width = stats?.videoWidth || stats?.hostTelemetry?.width || 0;
  const height = stats?.videoHeight || stats?.hostTelemetry?.height || 0;

  const handleCopy = async () => {
    const text = buildDiagnosticsSummaryText({ stats, hostFeatureState, transportMode, webCodecsFps });
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1800);
      }
    } catch {
      // 忽略受限剪贴板权限错误
    }
  };

  return (
    <div
      className="surface-card telemetry-diagnostics-popover"
      role="dialog"
      aria-label={COPY.remote.diagnosticsTitle}
      data-testid="telemetry-diagnostics-popover"
      onClick={(e) => e.stopPropagation()}
    >
      <div className="telemetry-diagnostics-header">
        <span className="telemetry-diagnostics-title">
          <Activity size={14} aria-hidden="true" />
          <strong>{COPY.remote.diagnosticsTitle}</strong>
        </span>
        <div className="remote-toolbar-group">
          <button
            type="button"
            className="btn btn-sm"
            data-testid="diagnostics-copy-btn"
            onClick={() => { void handleCopy(); }}
          >
            {copied ? <Check size={13} aria-hidden="true" /> : <Copy size={13} aria-hidden="true" />}
            <span>{copied ? COPY.remote.diagnosticsCopied : COPY.remote.diagnosticsCopyBtn}</span>
          </button>
          <button
            type="button"
            className="btn btn-sm btn-ghost"
            aria-label={COPY.devices.closeDrawer}
            onClick={onClose}
          >
            <X size={14} aria-hidden="true" />
          </button>
        </div>
      </div>

      {!stats && !hostFeatureState ? (
        <p className="field-hint" style={{ margin: 0 }}>{COPY.remote.diagnosticsNoData}</p>
      ) : (
        <dl className="telemetry-diagnostics-grid mono">
          <dt>{COPY.remote.diagnosticsRtt}</dt>
          <dd>{stats?.rttMs != null ? `${stats.rttMs} ms` : '--'}</dd>

          <dt>{COPY.remote.diagnosticsFps}</dt>
          <dd>{renderFps} FPS{encodeFps != null ? ` / ${encodeFps} FPS` : ''}</dd>

          <dt>{COPY.remote.diagnosticsResolution}</dt>
          <dd>{width}×{height}</dd>

          <dt>{COPY.remote.diagnosticsBitrate}</dt>
          <dd>{bitrate} kbps</dd>

          <dt>{COPY.remote.diagnosticsPacketLoss}</dt>
          <dd>{stats?.packetsLost ?? 0}</dd>

          <dt>{COPY.remote.diagnosticsIcePath}</dt>
          <dd>{COPY.icePath[icePath]}</dd>

          <dt>{COPY.remote.diagnosticsCodec}</dt>
          <dd>{formatActiveCodecSummary(hostFeatureState, stats)}</dd>

          <dt>{COPY.remote.diagnosticsCapture}</dt>
          <dd>{formatCaptureLabel(hostFeatureState?.capture_pixel_format)}</dd>

          <dt>{COPY.remote.diagnosticsGpu}</dt>
          <dd>{hostFeatureState?.gpu_adapter ?? '--'}</dd>

          <dt>{COPY.remote.diagnosticsInput}</dt>
          <dd>{formatInputBackendLabel(hostFeatureState?.input_backend)}</dd>
        </dl>
      )}
    </div>
  );
};
