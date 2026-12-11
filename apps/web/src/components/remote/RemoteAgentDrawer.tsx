import { useState, type FormEvent } from 'react';
import { Activity, Bot, ClipboardList, Hand, Play, Shield, Square } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import {
  isAgentOwnershipMode,
  type AgentTaskReport,
  type BuiltinAgentTaskRequest,
  type ControlOwnershipState,
  type ObserveMode,
} from '../../protocol/messages';

const agentCopy = COPY.remote.agent;
const observeModes: ObserveMode[] = ['auto', 'hybrid', 'ui_tree_only', 'vision_only'];

export interface RemoteAgentDrawerProps {
  connected: boolean;
  ownershipState: ControlOwnershipState | null;
  agentTask: AgentTaskReport | null;
  recentTasks: AgentTaskReport[];
  monitorIndex: number;
  onHumanTakeover: () => void;
  onStart: (request: BuiltinAgentTaskRequest) => boolean;
  onCancel: (taskId?: string) => boolean;
  onSetExternalAllowed: (allowed: boolean) => boolean;
}

function agentProgressPercent(report: AgentTaskReport): number {
  return Math.min(100, Math.max(0, report.progress_percent));
}

export function RemoteAgentTakeoverBanner({
  ownershipState, agentTask, isFullscreen, onHumanTakeover,
}: Pick<RemoteAgentDrawerProps, 'ownershipState' | 'agentTask' | 'onHumanTakeover'> & { isFullscreen: boolean }) {
  if (!ownershipState || !isAgentOwnershipMode(ownershipState.mode)) return null;
  const showProgress = agentTask?.status === 'running' && agentTask.source === ownershipState.mode
    && (!ownershipState.active_task_id || agentTask.task_id === ownershipState.active_task_id);
  return (
    <div className="alert-banner agent-takeover-banner" data-tone="warn" data-testid="agent-takeover-banner"
      style={isFullscreen ? { order: 1 } : undefined}>
      <div className="agent-banner-status" role="status">
        <strong>{agentCopy.ownership[ownershipState.mode]}</strong>
        {showProgress && (
          <span>{agentCopy.bannerProgress(agentProgressPercent(agentTask), agentTask.current_phase)}</span>
        )}
      </div>
      <button type="button" className="btn btn-sm btn-primary" data-testid="human-takeover-btn"
        onClick={onHumanTakeover}>
        <Hand size={15} aria-hidden="true" />
        {COPY.remote.humanTakeoverAction}
      </button>
    </div>
  );
}

export function RemoteAgentDrawer({
  connected, ownershipState, agentTask, recentTasks, monitorIndex, onHumanTakeover, onStart, onCancel,
  onSetExternalAllowed,
}: RemoteAgentDrawerProps) {
  const [goal, setGoal] = useState('');
  const [observeMode, setObserveMode] = useState<ObserveMode>('auto');
  const [maxSteps, setMaxSteps] = useState('12');
  const [dryRun, setDryRun] = useState(false);
  const [apiBaseUrl, setApiBaseUrl] = useState('');
  const [model, setModel] = useState('');
  const [apiKey, setApiKey] = useState('');
  const [sendFailed, setSendFailed] = useState(false);

  const mode = ownershipState?.mode;
  const busy = isAgentOwnershipMode(mode);
  const paused = ownershipState?.agent_paused ?? false;
  const externalAllowed = (ownershipState?.external_agent_allowed ?? false) && !paused;
  const externalStatus = paused ? agentCopy.externalPaused
    : externalAllowed ? agentCopy.externalAllowed : agentCopy.externalLocked;
  const externalAction = paused ? agentCopy.externalResume
    : externalAllowed ? agentCopy.externalDisable : agentCopy.externalEnable;
  const stepLimit = Number(maxSteps);
  const canStart = connected && !busy;
  const latestFinished = recentTasks[0];
  const report = agentTask ?? latestFinished;
  const summaryReport = report?.status === 'running' || report?.status === 'idle' ? latestFinished : report;

  const startTask = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!canStart || !goal.trim() || !Number.isInteger(stepLimit) || stepLimit < 1 || stepLimit > 50) return;
    const sent = onStart({
      goal: goal.trim(),
      monitor_index: monitorIndex,
      observe_mode: observeMode,
      max_steps: stepLimit,
      dry_run: dryRun,
      api_base_url: apiBaseUrl.trim() || undefined,
      model: model.trim() || undefined,
      api_key: apiKey.trim() || undefined,
    });
    setSendFailed(!sent);
    if (sent) setApiKey('');
  };

  return (
    <>
      <h2 className="card-title agent-heading"><Bot size={20} aria-hidden="true" />{agentCopy.title}</h2>

      <section className="agent-card" data-testid="agent-ownership-card">
        <h3 className="agent-heading"><Shield size={16} aria-hidden="true" />{agentCopy.ownershipTitle}</h3>
        <div className="agent-card-row">
          <span className="pill" data-tone={busy ? 'warn' : mode === 'human' ? 'ok' : undefined}>
            {agentCopy.ownership[mode ?? 'unowned']}
          </span>
          {ownershipState && <span className="agent-meta mono">#{ownershipState.epoch}</span>}
        </div>
        {ownershipState?.active_actor && <p className="agent-meta">{agentCopy.actor(ownershipState.active_actor)}</p>}
        {busy && (
          <button type="button" className="btn btn-sm btn-primary" data-testid="drawer-human-takeover-btn"
            disabled={!connected} onClick={onHumanTakeover}>
            <Hand size={15} aria-hidden="true" />{COPY.remote.humanTakeoverAction}
          </button>
        )}
        <div className="agent-permission">
          <p className="agent-meta">{ownershipState ? externalStatus : agentCopy.waitingOwnership}</p>
          <button type="button" className="btn btn-sm" data-testid="external-agent-toggle-btn"
            disabled={!connected || !ownershipState} onClick={() => setSendFailed(!onSetExternalAllowed(!externalAllowed))}>
            {externalAction}
          </button>
        </div>
      </section>

      <form className="agent-card" data-testid="builtin-agent-form" onSubmit={startTask}>
        <h3 className="agent-heading"><Play size={16} aria-hidden="true" />{agentCopy.formTitle}</h3>
        <label className="agent-field">
          <span className="field-label">{agentCopy.goal}</span>
          <textarea className="textarea agent-goal" data-testid="builtin-agent-goal" required rows={3}
            value={goal} onChange={(event) => setGoal(event.currentTarget.value)} placeholder={agentCopy.goalPlaceholder} />
        </label>
        <div className="agent-form-grid">
          <label className="agent-field">
            <span className="field-label">{agentCopy.observeMode}</span>
            <select className="select" data-testid="builtin-agent-mode" value={observeMode}
              onChange={(event) => setObserveMode(event.currentTarget.value as ObserveMode)}>
              {observeModes.map((option) => <option key={option} value={option}>{agentCopy.observeModes[option]}</option>)}
            </select>
          </label>
          <label className="agent-field">
            <span className="field-label">{agentCopy.maxSteps}</span>
            <input className="input" type="number" data-testid="builtin-agent-max-steps" min={1} max={50} step={1}
              required value={maxSteps} onChange={(event) => setMaxSteps(event.currentTarget.value)} />
          </label>
        </div>
        <label className="input-prefs-toggle">
          <input type="checkbox" data-testid="builtin-agent-dry-run" checked={dryRun}
            onChange={(event) => setDryRun(event.currentTarget.checked)} />
          <span>{agentCopy.dryRun}</span>
        </label>
        <details className="agent-api-overrides">
          <summary>{agentCopy.apiOverride}</summary>
          <div className="agent-api-fields">
            <label className="agent-field">
              <span className="field-label">{agentCopy.apiBaseUrl}</span>
              <input className="input" type="url" value={apiBaseUrl}
                onChange={(event) => setApiBaseUrl(event.currentTarget.value)} />
            </label>
            <label className="agent-field">
              <span className="field-label">{agentCopy.apiModel}</span>
              <input className="input" value={model} onChange={(event) => setModel(event.currentTarget.value)} />
            </label>
            <label className="agent-field">
              <span className="field-label">{agentCopy.apiKey}</span>
              <input className="input" type="password" autoComplete="off" value={apiKey}
                onChange={(event) => setApiKey(event.currentTarget.value)} />
            </label>
          </div>
        </details>
        {busy && <p className="agent-meta" role="status">{agentCopy.busy}</p>}
        {!connected && <p className="agent-meta">{agentCopy.disconnected}</p>}
        <div className="agent-card-row">
          <button type="submit" className="btn btn-sm btn-primary" data-testid="builtin-agent-start-btn" disabled={!canStart}>
            <Play size={14} aria-hidden="true" />{agentCopy.start}
          </button>
          {mode === 'builtin_agent' && (
            <button type="button" className="btn btn-sm" data-testid="builtin-agent-cancel-btn" disabled={!connected}
              onClick={() => setSendFailed(!onCancel(ownershipState?.active_task_id ?? undefined))}>
              <Square size={14} aria-hidden="true" />{agentCopy.cancel}
            </button>
          )}
        </div>
      </form>
      {sendFailed && <div className="alert-banner" data-tone="warn" role="status">{agentCopy.sendFailed}</div>}

      <AgentProgress report={report} />

      <section className="agent-card" data-testid="agent-summary-card">
        <h3 className="agent-heading"><ClipboardList size={16} aria-hidden="true" />{agentCopy.summary}</h3>
        {summaryReport ? (
          <div className="agent-summary-box">
            <AgentReportBadges report={summaryReport} />
            <p>{summaryReport.summary || summaryReport.last_error || agentCopy.noSummary}</p>
          </div>
        ) : <p className="agent-meta">{agentCopy.noSummary}</p>}
        {recentTasks.length > 0 && (
          <>
            <h4 className="agent-section-label">{agentCopy.history}</h4>
            <ul className="agent-history-list">
              {recentTasks.map((task) => (
                <li key={task.task_id}>
                  <AgentReportBadges report={task} />
                  <p>{task.summary || task.last_error || task.goal}</p>
                </li>
              ))}
            </ul>
          </>
        )}
      </section>
    </>
  );
}

function AgentReportBadges({ report }: { report: AgentTaskReport }) {
  const tone = report.status === 'completed' ? 'ok' : report.status === 'failed' ? 'danger'
    : report.status === 'interrupted_by_human' ? 'warn' : undefined;
  return (
    <div className="agent-card-row">
      <span className="pill" data-tone="accent">{agentCopy.source[report.source]}</span>
      <span className="pill" data-tone={tone}>{agentCopy.status[report.status]}</span>
    </div>
  );
}

function AgentProgress({ report }: { report: AgentTaskReport | undefined }) {
  const progress = report ? agentProgressPercent(report) : 0;
  const steps = [...(report?.steps ?? [])].sort((first, second) =>
    first.timestamp_ms - second.timestamp_ms || first.step_index - second.step_index);
  return (
    <section className="agent-card" data-testid="agent-progress-card">
      <h3 className="agent-heading"><Activity size={16} aria-hidden="true" />{agentCopy.progress}</h3>
      {report ? (
        <>
          <AgentReportBadges report={report} />
          {report.goal && <p>{report.goal}</p>}
          <div className="agent-card-row agent-progress-label">
            <span className="agent-meta mono">{report.current_step} / {report.max_steps}</span>
            <strong className="mono">{progress}%</strong>
          </div>
          <div className="agent-progress-track" role="progressbar" aria-label={agentCopy.progress}
            aria-valuemin={0} aria-valuemax={100} aria-valuenow={progress}>
            <div className="agent-progress-fill" style={{ width: `${progress}%` }} />
          </div>
          {report.current_phase && <p>{report.current_phase}</p>}
          <p className="agent-meta">{agentCopy.channels(report.ui_tree_actions, report.vision_actions)}</p>
          {steps.length > 0 && (
            <ol className="agent-step-list" aria-label={agentCopy.timeline} data-testid="agent-step-list">
              {steps.map((step, index) => (
                <li className="agent-step-item" key={`${step.timestamp_ms}-${step.step_index}-${index}`}>
                  <span className="agent-step-index mono">{step.step_index}</span>
                  <div>
                    <strong>{step.action_summary || step.action_kind}</strong>
                    <p className="agent-meta">{agentCopy.channel[step.channel]} · {step.status}</p>
                    {step.detail && <p>{step.detail}</p>}
                  </div>
                </li>
              ))}
            </ol>
          )}
        </>
      ) : <p className="agent-meta">{agentCopy.noTasks}</p>}
    </section>
  );
}
