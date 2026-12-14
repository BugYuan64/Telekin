/**
 * 远程桌面端到端文件传输抽屉组件（桌面端侧抽屉与移动端二级面板共用）。
 *
 * 职责：
 * - 提供同名文件冲突策略选择（重命名 / 覆盖 / 跳过）、多文件选择与拖放提示；
 * - 实时展示文件传输队列的进度条、已传体积、吞吐速率、状态徽章与远端保存路径；
 * - 支持暂停、继续、取消进行中的传输及一键清理已结束的历史任务。
 */

import { useRef, type ChangeEvent, type DragEvent } from 'react';
import { FolderUp, Pause, Play, Trash2, Upload, X } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { FileConflictPolicy } from '../../protocol/messages';
import type { FileTransferItem, FileTransferStatus } from '../../rtc/remoteSession';

export interface FileTransferDrawerProps {
  connected: boolean;
  items: readonly FileTransferItem[];
  conflictPolicy: FileConflictPolicy;
  onConflictPolicyChange: (policy: FileConflictPolicy) => void;
  onSendFiles: (files: FileList | File[]) => void;
  onPauseTransfer?: (id: string) => void;
  onResumeTransfer?: (id: string) => void;
  onCancelTransfer: (id: string) => void;
  onClearFinished: () => void;
}

const STATUS_TONES: Record<FileTransferStatus, 'ok' | 'warn' | 'danger' | 'accent'> = {
  offering: 'accent',
  transferring: 'accent',
  paused: 'warn',
  completed: 'ok',
  skipped: 'warn',
  cancelled: 'warn',
  error: 'danger',
};

/** 将字节数格式化为易读的人类单位（B / KB / MB / GB）。 */
function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

/** 计算单个文件传输项的百分比进度（0–100）。 */
function computeProgressPercent(item: FileTransferItem): number {
  if (item.status === 'completed') return 100;
  if (item.fileSize <= 0) return item.status === 'skipped' ? 100 : 0;
  return Math.min(100, Math.max(0, Math.round((item.bytesSent / item.fileSize) * 100)));
}

/** 渲染端到端文件发送控件、冲突策略选择器与实时传输任务列表。 */
export function FileTransferDrawer({
  connected,
  items,
  conflictPolicy,
  onConflictPolicyChange,
  onSendFiles,
  onPauseTransfer,
  onResumeTransfer,
  onCancelTransfer,
  onClearFinished,
}: FileTransferDrawerProps) {
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const hasFinishedItems = items.some(
    (item) => item.status !== 'offering' && item.status !== 'transferring' && item.status !== 'paused',
  );

  const handleFileChange = (event: ChangeEvent<HTMLInputElement>) => {
    const files = event.currentTarget.files;
    if (files && files.length > 0) {
      onSendFiles(files);
    }
    event.currentTarget.value = '';
  };

  const handleDragOver = (event: DragEvent<HTMLDivElement>) => {
    if (!connected) return;
    event.preventDefault();
  };

  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    if (!connected) return;
    event.preventDefault();
    const files = event.dataTransfer?.files;
    if (files && files.length > 0) {
      onSendFiles(files);
    }
  };

  return (
    <div
      className="form-stack file-transfer-drawer"
      data-testid="file-transfer-drawer"
      onDragOver={handleDragOver}
      onDrop={handleDrop}
    >
      <h2 className="card-title agent-heading">
        <FolderUp size={18} aria-hidden="true" />
        <span>{COPY.remote.fileTransferTitle}</span>
      </h2>

      <div>
        <label className="field-label" htmlFor="file-conflict-policy">
          {COPY.remote.fileTransferConflictLabel}
        </label>
        <select
          id="file-conflict-policy"
          className="select"
          data-testid="file-conflict-policy-select"
          value={conflictPolicy}
          onChange={(event) => onConflictPolicyChange(event.currentTarget.value as FileConflictPolicy)}
        >
          <option value="rename">{COPY.remote.fileConflictRename}</option>
          <option value="overwrite">{COPY.remote.fileConflictOverwrite}</option>
          <option value="skip">{COPY.remote.fileConflictSkip}</option>
        </select>
      </div>

      <input
        ref={fileInputRef}
        type="file"
        multiple
        hidden
        aria-hidden="true"
        data-testid="file-transfer-input"
        onChange={handleFileChange}
      />

      <div className="remote-toolbar-group">
        <button
          type="button"
          className="btn btn-sm btn-primary"
          data-testid="file-transfer-pick-btn"
          disabled={!connected}
          onClick={() => fileInputRef.current?.click()}
        >
          <Upload size={14} aria-hidden="true" />
          <span>{COPY.remote.fileTransferPick}</span>
        </button>

        {hasFinishedItems && (
          <button
            type="button"
            className="btn btn-sm"
            data-testid="file-transfer-clear-btn"
            onClick={onClearFinished}
          >
            <Trash2 size={14} aria-hidden="true" />
            <span>{COPY.remote.fileTransferClearDone}</span>
          </button>
        )}
      </div>

      <p className="field-hint" style={{ marginTop: 0 }}>
        {COPY.remote.fileTransferDropHint}
      </p>

      {items.length === 0 ? (
        <p className="agent-meta" data-testid="file-transfer-empty">
          {COPY.remote.fileTransferEmpty}
        </p>
      ) : (
        <ul className="file-transfer-list" data-testid="file-transfer-list">
          {items.map((item) => {
            const percent = computeProgressPercent(item);
            const active = item.status === 'offering' || item.status === 'transferring';
            const canPause = item.status === 'transferring' && Boolean(onPauseTransfer);
            const canResume = item.status === 'paused' && Boolean(onResumeTransfer);
            const cancellable =
              item.status === 'offering' || item.status === 'transferring' || item.status === 'paused';
            const displayName =
              item.resolvedName && item.resolvedName !== item.fileName
                ? `${item.fileName} → ${item.resolvedName}`
                : item.fileName;

            return (
              <li
                key={item.transferId}
                className="agent-card file-transfer-item"
                data-testid={`file-transfer-item-${item.transferId}`}
                data-status={item.status}
              >
                <div className="agent-card-row" style={{ justifyContent: 'space-between', gap: 8 }}>
                  <strong className="file-transfer-name" title={displayName}>
                    {displayName}
                  </strong>
                  <span className="pill" data-tone={STATUS_TONES[item.status]}>
                    {COPY.remote.fileTransferStatus[item.status]}
                  </span>
                </div>

                <div
                  className="agent-progress-track"
                  role="progressbar"
                  aria-label={item.fileName}
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={percent}
                >
                  <div className="agent-progress-fill" style={{ width: `${percent}%` }} />
                </div>

                <div className="agent-card-row agent-progress-label">
                  <span className="agent-meta mono">
                    {formatBytes(item.bytesSent)} / {formatBytes(item.fileSize)}
                    {active && item.speedBps > 0 ? ` · ${formatBytes(item.speedBps)}/s` : ''}
                  </span>
                  <strong className="mono">{percent}%</strong>
                </div>

                {item.savedPath && (
                  <p className="agent-meta mono" title={item.savedPath}>
                    {COPY.remote.fileTransferSavedTo} {item.savedPath}
                  </p>
                )}

                {item.error && (
                  <div className="alert-banner" data-tone="danger" role="status">
                    <span>{item.error}</span>
                  </div>
                )}

                {(canPause || canResume || cancellable) && (
                  <div className="agent-card-row" style={{ gap: 8 }}>
                    {canPause && onPauseTransfer && (
                      <button
                        type="button"
                        className="btn btn-sm"
                        data-testid={`file-transfer-pause-${item.transferId}`}
                        onClick={() => onPauseTransfer(item.transferId)}
                      >
                        <Pause size={13} aria-hidden="true" />
                        <span>{COPY.remote.fileTransferPause}</span>
                      </button>
                    )}
                    {canResume && onResumeTransfer && (
                      <button
                        type="button"
                        className="btn btn-sm btn-primary"
                        data-testid={`file-transfer-resume-${item.transferId}`}
                        onClick={() => onResumeTransfer(item.transferId)}
                      >
                        <Play size={13} aria-hidden="true" />
                        <span>{COPY.remote.fileTransferResume}</span>
                      </button>
                    )}
                    {cancellable && (
                      <button
                        type="button"
                        className="btn btn-sm"
                        data-testid={`file-transfer-cancel-${item.transferId}`}
                        onClick={() => onCancelTransfer(item.transferId)}
                      >
                        <X size={13} aria-hidden="true" />
                        <span>{COPY.devices.cancelAction}</span>
                      </button>
                    )}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
