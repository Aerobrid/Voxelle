import { useEffect, useRef, useState } from "react";
import { core, onModelDownloadProgress } from "../ipc/bridge";
import type { BenchmarkReport, DownloadProgress, ModelInfo } from "../ipc/types";
import { errorText, useCore } from "../state/useCore";
import { Gate } from "../components/Gate";
import { Modal } from "../components/Modal";
import { toast } from "../state/store";
import { cpuAdvice, hardwareChangeText, speedText } from "../state/derive";

function fmtSize(bytes: number): string {
  const mb = bytes / (1024 * 1024);
  return mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${mb.toFixed(0)} MB`;
}

function InstalledCard({ m, recommended, onChange }: { m: ModelInfo; recommended: boolean; onChange: () => void }) {
  const [busy, setBusy] = useState<string | null>(null);
  const [confirmRemove, setConfirmRemove] = useState(false);

  const select = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (m.selected || busy != null) return;
    setBusy("select");
    core.selectModel(m.id).then(
      () => {
        setBusy(null);
        toast(`Selected ${m.name}`);
        onChange();
      },
      (err) => {
        setBusy(null);
        toast(errorText(err), "error");
      },
    );
  };

  const verify = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (busy != null) return;
    setBusy("verify");
    core.verifyModel(m.id).then(
      (ok) => {
        setBusy(null);
        toast(ok ? "Checksum verified" : "Checksum mismatch", ok ? "ok" : "error");
        onChange();
      },
      (err) => {
        setBusy(null);
        toast(errorText(err), "error");
      },
    );
  };

  const remove = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (busy != null) return;
    setBusy("remove");
    core.removeModel(m.id).then(
      () => {
        setBusy(null);
        setConfirmRemove(false);
        toast(`Removed ${m.name}`);
        onChange();
      },
      (err) => {
        setBusy(null);
        toast(errorText(err), "error");
      },
    );
  };

  const langLabel = m.languages.includes("multilingual") ? "Multilingual" : "English";

  return (
    <div
      className={`card${m.selected ? " card--selected" : " card--selectable"}`}
      onClick={!m.selected ? select : undefined}
    >
      <div className="row-between" style={{ alignItems: "center" }}>
        <div>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <h2 style={{ margin: 0, fontSize: "15px", fontWeight: 600 }}>{m.name}</h2>
            {m.userAdded && <span className="tag">Custom</span>}
            {m.integrityVerified && <span className="tag tag--ok">Verified</span>}
            {recommended && <span className="tag tag--accent">Recommended</span>}
          </div>
          <div className="model__meta" style={{ margin: "4px 0 0" }}>
            <span>{fmtSize(m.sizeBytes)}</span>
            {m.memoryMb > 0 && <span>~{m.memoryMb} MB RAM</span>}
            <span>{langLabel}</span>
            {m.measuredRtf != null && (
              <span>
                {speedText(m.measuredRtf)} ({m.measuredBackend ?? "CPU"})
              </span>
            )}
          </div>
        </div>
        <div className="actions" onClick={(e) => e.stopPropagation()}>
          {m.selected ? (
            <span className="tag tag--accent">Active</span>
          ) : (
            <button className="btn btn--primary btn--sm" disabled={busy != null} onClick={select}>
              {busy === "select" ? "Loading…" : "Select"}
            </button>
          )}
          {confirmRemove ? (
            <>
              <button className="btn btn--danger btn--sm" disabled={busy != null} onClick={remove}>
                Delete
              </button>
              <button className="btn btn--ghost btn--sm" onClick={() => setConfirmRemove(false)}>
                Keep
              </button>
            </>
          ) : (
            <button className="btn btn--ghost btn--sm" disabled={busy != null} onClick={() => setConfirmRemove(true)}>
              Remove
            </button>
          )}
        </div>
      </div>

      <details className="details" onClick={(e) => e.stopPropagation()}>
        <summary>Details</summary>
        <dl className="metrics">
          <div><dt>License</dt><dd>{m.license}</dd></div>
          {m.path && <div style={{ gridColumn: "1 / -1" }}><dt>Path</dt><dd className="path">{m.path}</dd></div>}
          {m.sha256 && <div style={{ gridColumn: "1 / -1" }}><dt>SHA-256</dt><dd className="path">{m.sha256}</dd></div>}
        </dl>
        {!m.userAdded && !m.integrityVerified && (
          <div style={{ marginTop: 10 }}>
            <button type="button" className="btn btn--ghost btn--sm" disabled={busy != null} onClick={verify}>
              {busy === "verify" ? "Verifying…" : "Verify checksum"}
            </button>
          </div>
        )}
      </details>
    </div>
  );
}

export function ModelManager() {
  const [q, reload] = useCore(() => core.listModels(), []);
  const [caps, reloadCaps] = useCore(() => core.asrCapabilities(), []);
  const [hardware, reloadHardware] = useCore(() => core.hardwareStatus(), []);
  const [dir] = useCore(() => core.getModelDir(), []);
  const [settings] = useCore(() => core.getSettings(), []);
  const [consentModel, setConsentModel] = useState<ModelInfo | null>(null);
  const [downloading, setDownloading] = useState<DownloadProgress | null>(null);
  const [benchBusy, setBenchBusy] = useState(false);
  const [benchReport, setBenchReport] = useState<BenchmarkReport | null>(null);

  // Progress events can arrive after the download call has settled; applying one then would leave
  // the row stuck on "downloading", so only the active download's events count.
  const activeDownload = useRef<string | null>(null);

  useEffect(() => {
    let disposed = false;
    let unsub: (() => void) | undefined;
    onModelDownloadProgress((p) => {
      if (!disposed && activeDownload.current === p.id) setDownloading(p);
    }).then((fn) => {
      if (disposed) fn();
      else unsub = fn;
    });
    return () => {
      disposed = true;
      unsub?.();
    };
  }, []);

  const selected = q.status === "ok" ? q.data.find((m) => m.selected) : undefined;
  const advice =
    selected && caps.status === "ok" && settings.status === "ok"
      ? cpuAdvice({
          modelName: selected.name,
          memoryMb: selected.memoryMb,
          measuredCpuRtf: selected.measuredBackend === "CPU" ? selected.measuredRtf : null,
          gpuActive: caps.data.gpuActive,
          gpuCompiled: caps.data.gpuCompiled,
          gpuDetected: caps.data.gpuDevice != null,
          preferGpu: settings.data.preferGpu,
        })
      : null;
  const hardwareChange = hardware.status === "ok" ? hardware.data.change : null;
  const dismissHardwareNotice = () =>
    core.dismissHardwareNotice().then(reloadHardware, (e) => toast(errorText(e), "error"));
  const openFolder = () => core.openModelFolder().catch((e) => toast(errorText(e), "error"));

  const startDownload = (m: ModelInfo) => {
    setConsentModel(null);
    activeDownload.current = m.id;
    setDownloading({ id: m.id, downloadedBytes: 0, totalBytes: m.sizeBytes });
    core.downloadModel(m.id, true).then(
      () => {
        activeDownload.current = null;
        setDownloading(null);
        toast(`Installed ${m.name}`);
        reload();
      },
      (err) => {
        activeDownload.current = null;
        setDownloading(null);
        toast(errorText(err), "error");
      },
    );
  };

  const runBenchmark = () => {
    if (benchBusy) return;
    setBenchBusy(true);
    core.benchmarkModels().then(
      (rep) => {
        setBenchBusy(false);
        setBenchReport(rep);
        reload();
        reloadCaps();
        reloadHardware();
        toast(`Benchmarked ${rep.results.length} model(s)`);
      },
      (err) => {
        setBenchBusy(false);
        toast(errorText(err), "error");
      },
    );
  };

  return (
    <div className="page">
      <div className="page__head row-between" style={{ alignItems: "flex-end" }}>
        <div>
          <h1>Models</h1>
          <p className="sub">Local speech models on this device.</p>
        </div>
        {q.status === "ok" && q.data.some((m) => m.installed) && (
          <button className="btn btn--ghost btn--sm" disabled={benchBusy} onClick={runBenchmark}>
            {benchBusy ? "Benchmarking…" : "Run benchmark"}
          </button>
        )}
      </div>
      <div className="tiles" style={{ marginBottom: 18 }}>
        <div className="tile">
          <div className="tile__label">Acceleration</div>
          <div className="tile__value">
            {caps.status === "ok"
              ? !caps.data.gpuCompiled
                ? "CPU"
                : caps.data.gpuDevice == null
                  ? "CPU · no compatible GPU found"
                  : caps.data.gpuActive
                    ? `GPU (${caps.data.gpuBackend ?? "Vulkan"}) · active`
                    : `CPU · GPU available`
              : "—"}
          </div>
          {caps.status === "ok" && caps.data.gpuDevice && <div className="small muted">{caps.data.gpuDevice}</div>}
        </div>
        <div className="tile">
          <div className="tile__label">Model folder</div>
          <div className="path">{dir.status === "ok" ? dir.data : "—"}</div>
          <div className="actions" style={{ marginTop: 8 }}>
            <button className="btn btn--ghost btn--sm" onClick={openFolder}>
              Open folder
            </button>
            <button className="btn btn--ghost btn--sm" onClick={reload}>
              Rescan
            </button>
          </div>
        </div>
      </div>
      {hardwareChange && (
        <div className="notice notice--warn">
          <div>{hardwareChangeText(hardwareChange)}</div>
          <div className="actions" style={{ marginTop: 8 }}>
            {q.status === "ok" && q.data.some((m) => m.installed) && (
              <button className="btn btn--ghost btn--sm" disabled={benchBusy} onClick={runBenchmark}>
                {benchBusy ? "Benchmarking…" : "Run benchmark"}
              </button>
            )}
            <button className="btn btn--ghost btn--sm" onClick={dismissHardwareNotice}>
              Dismiss
            </button>
          </div>
        </div>
      )}
      {advice && <div className="notice notice--warn">{advice}</div>}
      <Gate q={q}>
        {(models) => {
          const installed = models.filter((m) => m.installed);
          const available = models.filter((m) => !m.installed);
          return (
            <>
              {installed.length === 0 ? (
                <div className="card" style={{ textAlign: "center", padding: "32px 20px" }}>
                  <p style={{ margin: "0 0 8px", fontSize: "15px", color: "var(--text-1)", fontWeight: 500 }}>
                    No speech models installed
                  </p>
                  <p className="small muted" style={{ margin: "0 0 16px", maxWidth: "44ch", marginLeft: "auto", marginRight: "auto" }}>
                    Download one below or drop a whisper.cpp <span className="mono">.bin</span> file into the model folder.
                  </p>
                  <button className="btn btn--ghost" onClick={openFolder}>
                    Open model folder
                  </button>
                </div>
              ) : (
                <div>
                  {installed.map((m) => (
                    <InstalledCard
                      key={m.id}
                      m={m}
                      recommended={benchReport?.recommendedId === m.id}
                      onChange={reload}
                    />
                  ))}
                </div>
              )}

              {available.length > 0 && (
                <section className="section">
                  <div className="section__head">
                    <h2>Available models</h2>
                  </div>
                  {available.map((m) => {
                    const isDownloading = downloading?.id === m.id;
                    const pct =
                      isDownloading && downloading.totalBytes
                        ? Math.min(100, Math.round((downloading.downloadedBytes / downloading.totalBytes) * 100))
                        : 0;
                    return (
                      <div className="card" key={m.id}>
                        <div className="row-between" style={{ alignItems: "center" }}>
                          <div>
                            <h2 style={{ margin: 0, fontSize: "15px", fontWeight: 600 }}>{m.name}</h2>
                            <div className="model__meta" style={{ margin: "4px 0 0" }}>
                              <span>{fmtSize(m.sizeBytes)}</span>
                              <span>~{m.memoryMb} MB RAM</span>
                              <span>{m.languages.includes("multilingual") ? "Multilingual" : "English"}</span>
                            </div>
                          </div>
                          <div className="actions">
                            {isDownloading ? (
                              <>
                                <span className="mono small muted">{pct}%</span>
                                <button
                                  className="btn btn--ghost btn--sm"
                                  onClick={() => core.cancelModelDownload()}
                                >
                                  Cancel
                                </button>
                              </>
                            ) : (
                              <button
                                className="btn btn--ghost btn--sm"
                                disabled={downloading != null}
                                onClick={() => setConsentModel(m)}
                              >
                                Download
                              </button>
                            )}
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </section>
              )}
            </>
          );
        }}
      </Gate>

      {consentModel && (
        <Modal title={`Download ${consentModel.name}`} onClose={() => setConsentModel(null)}>
          <p className="muted small" style={{ margin: "0 0 12px" }}>
            Size: <strong>{fmtSize(consentModel.sizeBytes)}</strong> · License: {consentModel.license}
          </p>
          <p className="path" style={{ margin: "0 0 12px" }}>
            {consentModel.source}
          </p>
          <p className="small muted" style={{ margin: 0 }}>
            Verified by SHA-256 checksum before loading.
          </p>
          <div className="modal__actions">
            <button className="btn btn--ghost" onClick={() => setConsentModel(null)}>
              Cancel
            </button>
            <button className="btn btn--primary" onClick={() => startDownload(consentModel)}>
              Download
            </button>
          </div>
        </Modal>
      )}
    </div>
  );
}
