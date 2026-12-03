import { useState } from "react";
import { core } from "../ipc/bridge";
import type { ModelInfo } from "../ipc/types";
import { errorText, useCore } from "../state/useCore";
import { Gate } from "../components/Gate";
import { toast } from "../state/store";
import { cpuAdvice, speedText } from "../state/derive";

function fmtSize(bytes: number): string {
  const mb = bytes / (1024 * 1024);
  return mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${mb.toFixed(0)} MB`;
}

function ModelCard({ m, onChange }: { m: ModelInfo; onChange: () => void }) {
  const [busy, setBusy] = useState<string | null>(null);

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

  const langLabel = m.languages.includes("multilingual") ? "Multilingual" : "English";

  return (
    <div
      className={`card${m.selected ? " card--selected" : " card--selectable"}`}
      onClick={!m.selected ? select : undefined}
    >
      <div className="row-between" style={{ alignItems: "center" }}>
        <div>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <h2 style={{ margin: 0, fontSize: "15px", fontWeight: 600 }}>{m.name}</h2>
            {m.userAdded && <span className="tag">Custom</span>}
            {m.integrityVerified && <span className="tag tag--ok">Verified</span>}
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
        <div className="actions">
          {m.selected ? (
            <span className="tag tag--accent">Active</span>
          ) : (
            <button className="btn btn--primary btn--sm" disabled={busy != null} onClick={select}>
              {busy === "select" ? "Loading…" : "Select"}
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
  const [caps] = useCore(() => core.asrCapabilities(), []);
  const [dir] = useCore(() => core.getModelDir(), []);
  const [settings] = useCore(() => core.getSettings(), []);
  const selected = q.status === "ok" ? q.data.find((m) => m.selected) : undefined;
  const advice =
    selected && caps.status === "ok" && settings.status === "ok"
      ? cpuAdvice({
          modelName: selected.name,
          memoryMb: selected.memoryMb,
          measuredCpuRtf: selected.measuredBackend === "CPU" ? selected.measuredRtf : null,
          gpuActive: caps.data.gpuActive,
          gpuCompiled: caps.data.gpuCompiled,
          preferGpu: settings.data.preferGpu,
        })
      : null;
  const openFolder = () => core.openModelFolder().catch((e) => toast(errorText(e), "error"));

  return (
    <div className="page">
      <div className="page__head">
        <h1>Models</h1>
        <p className="sub">Local speech models on this device.</p>
      </div>
      <div className="tiles" style={{ marginBottom: 18 }}>
        <div className="tile">
          <div className="tile__label">Acceleration</div>
          <div className="tile__value">
            {caps.status === "ok"
              ? caps.data.gpuCompiled
                ? `GPU (${caps.data.gpuBackend ?? "Vulkan"}) · ${caps.data.gpuActive ? "active" : "ready"}`
                : "CPU"
              : "—"}
          </div>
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
      {advice && <div className="notice notice--warn">{advice}</div>}
      <Gate q={q}>
        {(models) => {
          const installed = models.filter((m) => m.installed);
          if (installed.length === 0) {
            return (
              <div className="card" style={{ textAlign: "center", padding: "36px 20px" }}>
                <p style={{ margin: "0 0 8px", fontSize: "15px", color: "var(--text-1)", fontWeight: 500 }}>
                  No speech models found
                </p>
                <p className="small muted" style={{ margin: "0 0 16px", maxWidth: "44ch", marginLeft: "auto", marginRight: "auto" }}>
                  Drop a whisper.cpp <span className="mono">.bin</span> model into the model folder, then click Rescan.
                </p>
                <button className="btn btn--primary" onClick={openFolder}>
                  Open model folder
                </button>
              </div>
            );
          }

          return (
            <div>
              {installed.map((m) => (
                <ModelCard key={m.id} m={m} onChange={reload} />
              ))}
              <p className="small faint" style={{ marginTop: 18, textAlign: "center" }}>
                Drop any whisper.cpp <span className="mono">.bin</span> file into the model folder and click Rescan.
              </p>
            </div>
          );
        }}
      </Gate>
    </div>
  );
}
