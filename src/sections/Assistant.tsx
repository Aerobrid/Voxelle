import { useEffect, useState } from "react";
import { core, onAssistantVoicePrompt } from "../ipc/bridge";
import type { AssistantReply, AuditRecord, McpStatus, Settings } from "../ipc/types";
import { canStart, canStop } from "../ipc/transitions";
import { errorText, useCore } from "../state/useCore";
import { toast, useAppStore } from "../state/store";
import { Gate } from "../components/Gate";
import { Switch } from "../components/Switch";
import { ShortcutRecorder } from "../components/ShortcutRecorder";
import { IconCopy, IconTrash } from "../components/Icons";

function AssistantView({ initialSettings }: { initialSettings: Settings }) {
  const [s, setS] = useState(initialSettings);
  const snapshot = useAppStore((st) => st.snapshot);

  const [prompt, setPrompt] = useState("");
  const [contextText, setContextText] = useState("");
  const [showContext, setShowContext] = useState(false);
  const [reply, setReply] = useState<AssistantReply | null>(null);
  const [busy, setBusy] = useState(false);
  const [newFolder, setNewFolder] = useState("");

  const [mcp, reloadMcp] = useCore(() => core.mcpStatus(), []);
  const [audit, reloadAudit] = useCore(() => core.listAuditLog(), []);
  const [portInput, setPortInput] = useState(String(initialSettings.mcpHttpPort || 3847));
  const [tokenVisible, setTokenVisible] = useState(false);

  const runPrompt = (
    text: string,
    approval?: { tool: string; args: Record<string, unknown>; token: string } | null,
  ) => {
    if (!text.trim() || busy) return;
    setBusy(true);
    core
      .runAssistant(text, contextText.trim() ? contextText : null, approval ?? null)
      .then(
        (res) => {
          setBusy(false);
          setReply(res);
          reloadAudit();
        },
        (e) => {
          setBusy(false);
          toast(errorText(e), "error");
          reloadAudit();
        },
      );
  };

  useEffect(() => {
    let disposed = false;
    let unsub: (() => void) | undefined;
    onAssistantVoicePrompt((spoken) => {
      if (!disposed) {
        setPrompt(spoken);
        runPrompt(spoken, null);
      }
    }).then((fn) => {
      if (disposed) fn();
      else unsub = fn;
    });
    return () => {
      disposed = true;
      unsub?.();
    };
  }, [contextText]);

  const save = (patch: Partial<Settings>) =>
    core.updateSettings(patch).then(setS, (e) => toast(errorText(e), "error"));
  const saveShortcut = (patch: Partial<Settings>) => core.updateSettings(patch).then(setS);

  const st = snapshot.state;
  const toggleVoicePrompt = () => {
    if (canStop(st)) {
      core.stopDictation().catch((e) => {
        const msg = errorText(e);
        if (msg !== "cancelled") toast(msg, "error");
      });
    } else if (canStart(st)) {
      core.startAssistantVoice().catch((e) => toast(errorText(e), "error"));
    }
  };

  const addPaths = (paths: string[]) => {
    const incoming = paths.map((p) => p.trim()).filter(Boolean);
    if (incoming.length === 0) return;
    const next = [...s.approvedFolders];
    let added = 0;
    for (const p of incoming) {
      if (!next.includes(p)) {
        next.push(p);
        added++;
      }
    }
    if (added === 0) {
      toast("Selected path(s) already approved");
      return Promise.resolve();
    }
    return save({ approvedFolders: next }).then(() => {
      toast(`Approved ${added} path${added === 1 ? "" : "s"}`, "ok");
    });
  };

  const addFolder = () => {
    const trimmed = newFolder.trim();
    if (!trimmed) return;
    if (s.approvedFolders.includes(trimmed)) {
      setNewFolder("");
      return;
    }
    addPaths([trimmed])?.then(() => setNewFolder(""));
  };

  const browseApproved = (folders: boolean) => {
    core.pickApprovedPaths(folders).then(
      (picked) => {
        if (picked.length > 0) addPaths(picked);
      },
      (e) => toast(errorText(e), "error"),
    );
  };

  const removeFolder = (folder: string) => {
    save({ approvedFolders: s.approvedFolders.filter((f) => f !== folder) });
  };

  const insertAnswer = () => {
    if (!reply?.answer.trim()) return;
    core.insertAssistantText(reply.answer).then(
      (res) => {
        if (res.outcome === "inserted") toast("Inserted at cursor", "ok");
        else if (res.outcome === "copied-only") toast(res.message ?? "Copied to clipboard");
        else toast(res.message ?? "Could not insert", "error");
      },
      (e) => toast(errorText(e), "error"),
    );
  };

  const mcpData: McpStatus | null = mcp.status === "ok" ? mcp.data : null;
  const parsedPort = Number(portInput);

  const toggleMcpHttp = (enable: boolean) => {
    if (enable) {
      const p = Number.isInteger(parsedPort) && parsedPort >= 1024 ? parsedPort : undefined;
      core.mcpStartHttp(p).then(
        (next) => {
          setS((prev) => ({ ...prev, mcpHttpEnabled: next.running, mcpHttpPort: next.port }));
          setPortInput(String(next.port));
          reloadMcp();
          toast(`MCP HTTP listening on 127.0.0.1:${next.port}`, "ok");
        },
        (e) => toast(errorText(e), "error"),
      );
    } else {
      core.mcpStopHttp().then(
        (next) => {
          setS((prev) => ({ ...prev, mcpHttpEnabled: next.running }));
          reloadMcp();
          toast("MCP HTTP stopped");
        },
        (e) => toast(errorText(e), "error"),
      );
    }
  };

  const llmConfigured = Boolean(s.llmModel.trim());

  return (
    <>
      {!llmConfigured && (
        <div className="notice notice--warn">
          Configure a local LLM model in Settings to run Voice Assistant prompts.
        </div>
      )}

      <section className="section">
        <div className="section__head">
          <h2>Voice Assistant</h2>
          <div className="actions">
            <button
              className="btn btn--primary btn--sm"
              disabled={!(canStart(st) || canStop(st))}
              onClick={toggleVoicePrompt}
            >
              {canStop(st) ? "Stop & ask" : "Speak prompt"}
            </button>
          </div>
        </div>

        <div className="group">
          <div className="field">
            <span className="field__label">
              <span>Assistant hotkey</span>
              <span className="field__hint">Dictate a question without pasting directly into apps</span>
            </span>
            <span className="field__control">
              <ShortcutRecorder
                role="assistant"
                label="Assistant"
                value={s.assistantHotkey}
                allowClear
                onSave={(v) => saveShortcut({ assistantHotkey: v })}
              />
            </span>
          </div>
        </div>

        <div className="card" style={{ marginTop: 12 }}>
          <textarea
            className="transcript-edit"
            rows={3}
            placeholder="Ask about recent dictations, Word Coach words, or files in approved folders…"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            aria-label="Assistant prompt"
          />
          {showContext && (
            <textarea
              className="transcript-edit"
              rows={2}
              style={{ marginTop: 8 }}
              placeholder="Optional selected text or snippet (treated as untrusted data)…"
              value={contextText}
              onChange={(e) => setContextText(e.target.value)}
              aria-label="Optional context"
            />
          )}
          <div className="actions">
            <button
              className="btn btn--primary btn--sm"
              disabled={busy || !prompt.trim()}
              onClick={() => runPrompt(prompt, null)}
            >
              {busy ? "Thinking…" : "Ask"}
            </button>
            <button
              className="btn btn--ghost btn--sm"
              onClick={() => setShowContext((v) => !v)}
            >
              {showContext ? "Hide context" : "Add context"}
            </button>
            {busy && (
              <button className="btn btn--ghost btn--sm" onClick={() => core.cancelLlm()}>
                Cancel
              </button>
            )}
          </div>
        </div>

        {reply?.pendingApproval && (
          <div className="notice notice--warn" style={{ marginTop: 12 }}>
            <div style={{ flex: 1 }}>
              <div style={{ fontWeight: 600, marginBottom: 4 }}>
                Approval required ({reply.pendingApproval.risk}): {reply.pendingApproval.toolName}
              </div>
              <pre
                style={{
                  margin: "6px 0",
                  padding: 8,
                  borderRadius: 6,
                  background: "var(--bg-subtle, rgba(0,0,0,0.06))",
                  fontSize: 12,
                  whiteSpace: "pre-wrap",
                  wordBreak: "break-word",
                }}
              >
                {reply.pendingApproval.renderedArgs}
              </pre>
              <div className="actions">
                <button
                  className="btn btn--primary btn--sm"
                  disabled={busy}
                  onClick={() =>
                    runPrompt(prompt, {
                      tool: reply.pendingApproval!.toolName,
                      args: reply.pendingApproval!.args,
                      token: reply.pendingApproval!.token,
                    })
                  }
                >
                  Approve once
                </button>
                <button
                  className="btn btn--ghost btn--sm"
                  onClick={() => setReply({ ...reply, pendingApproval: null, answer: "Write action cancelled." })}
                >
                  Deny
                </button>
              </div>
            </div>
          </div>
        )}

        {reply && !reply.pendingApproval && (
          <div className="card" style={{ marginTop: 12 }}>
            <div className="row__top">
              <span className="pill">{reply.isLocal ? "Local model" : "Remote model"}</span>
              <div className="actions">
                <button
                  className="btn btn--ghost btn--sm"
                  onClick={() =>
                    core.copyText(reply.answer).then(() => toast("Copied", "ok"))
                  }
                >
                  <IconCopy /> Copy
                </button>
                <button className="btn btn--sm" onClick={insertAnswer}>
                  Insert at cursor
                </button>
              </div>
            </div>
            <p className="transcript" style={{ marginTop: 8, whiteSpace: "pre-wrap" }}>
              {reply.answer}
            </p>
            {reply.trace.length > 0 && (
              <div className="field__hint" style={{ marginTop: 8 }}>
                Tools:{" "}
                {reply.trace.map((t, i) => (
                  <span key={`${t.tool}-${i}`}>
                    {i > 0 ? " · " : ""}
                    <code>{t.tool}</code> ({t.decision})
                  </span>
                ))}
              </div>
            )}
          </div>
        )}
      </section>

      <section className="section">
        <div className="section__head">
          <h2>Approved Folders &amp; Files</h2>
          <div className="actions">
            <button type="button" className="btn btn--sm" onClick={() => browseApproved(true)}>
              Browse folders…
            </button>
            <button type="button" className="btn btn--sm" onClick={() => browseApproved(false)}>
              Browse files…
            </button>
          </div>
        </div>
        <div className="card">
          <div className="field__hint" style={{ marginBottom: 10 }}>
            Only explicitly listed folders and files can be read by the assistant. Secrets, config, and Voxelle’s database are always blocked.
          </div>
          <div className="actions" style={{ marginBottom: 10 }}>
            <input
              className="input"
              style={{ flex: "1 1 220px" }}
              placeholder="C:\\Users\\you\\Documents\\Notes or file path"
              value={newFolder}
              onChange={(e) => setNewFolder(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && addFolder()}
              aria-label="Folder or file path to approve"
            />
            <button type="button" className="btn btn--sm" disabled={!newFolder.trim()} onClick={addFolder}>
              Add path
            </button>
          </div>
          {s.approvedFolders.length === 0 ? (
            <div className="field__hint">No folders or files approved.</div>
          ) : (
            <div className="list">
              {s.approvedFolders.map((folder) => (
                <div key={folder} className="row">
                  <div className="row__top">
                    <span className="row__main" style={{ fontSize: 13 }}>
                      <code>{folder}</code>
                    </span>
                    <button
                      type="button"
                      className="btn btn--ghost btn--sm"
                      aria-label={`Remove ${folder}`}
                      onClick={() => removeFolder(folder)}
                    >
                      <IconTrash />
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </section>

      <section className="section">
        <div className="section__head">
          <h2>MCP Server</h2>
        </div>
        <div className="group">
          <div className="field">
            <span className="field__label">
              <span>stdio transport</span>
              <span className="field__hint">Recommended for Claude Desktop, Cursor, or local MCP clients</span>
            </span>
            <span className="field__control">
              <code>voxelle --mcp</code>
              <button
                className="btn btn--ghost btn--sm"
                onClick={() =>
                  core.copyText("voxelle --mcp").then(() => toast("Command copied", "ok"))
                }
              >
                <IconCopy />
              </button>
            </span>
          </div>

          <div className="field">
            <span className="field__label">
              <span>Loopback HTTP server</span>
              <span className="field__hint">
                Binds strictly to 127.0.0.1 with Host, Origin, and Bearer token checks
              </span>
            </span>
            <span className="field__control">
              <Switch
                label="Loopback HTTP MCP server"
                checked={mcpData?.running ?? s.mcpHttpEnabled}
                onChange={toggleMcpHttp}
              />
            </span>
          </div>

          <div className="field">
            <span className="field__label">
              <span>HTTP port</span>
              <span className="field__hint">{mcpData?.endpoint ?? `http://127.0.0.1:${portInput}/mcp`}</span>
            </span>
            <span className="field__control">
              <input
                className="input"
                style={{ width: 90 }}
                type="number"
                min={1024}
                max={65535}
                value={portInput}
                onChange={(e) => setPortInput(e.target.value)}
                onBlur={() => {
                  const p = Number(portInput);
                  if (Number.isInteger(p) && p >= 1024 && p <= 65535 && p !== s.mcpHttpPort) {
                    save({ mcpHttpPort: p });
                  }
                }}
                aria-label="MCP HTTP port"
              />
            </span>
          </div>

          <div className="field">
            <span className="field__label">
              <span>Bearer token</span>
              <span className="field__hint">Required in Authorization header for HTTP requests</span>
            </span>
            <span className="field__control">
              <code style={{ fontSize: 12, wordBreak: "break-all" }}>
                {mcpData?.token
                  ? tokenVisible
                    ? mcpData.token
                    : `${mcpData.token.slice(0, 8)}••••••••`
                  : "—"}
              </code>
              <button
                className="btn btn--ghost btn--sm"
                onClick={() => setTokenVisible((v) => !v)}
              >
                {tokenVisible ? "Hide" : "Reveal"}
              </button>
              <button
                className="btn btn--ghost btn--sm"
                disabled={!mcpData?.token}
                onClick={() =>
                  mcpData?.token &&
                  core.copyText(mcpData.token).then(() => toast("Token copied", "ok"))
                }
              >
                <IconCopy />
              </button>
              <button
                className="btn btn--ghost btn--sm"
                onClick={() =>
                  core.mcpRegenerateToken().then(
                    () => {
                      reloadMcp();
                      toast("MCP token rotated", "ok");
                    },
                    (e) => toast(errorText(e), "error"),
                  )
                }
              >
                Rotate
              </button>
            </span>
          </div>

          <div className="field">
            <span className="field__label">
              <span>Allow vocabulary writes via MCP</span>
              <span className="field__hint">Allows save_vocabulary_word when off MCP is read-only</span>
            </span>
            <span className="field__control">
              <Switch
                label="Allow vocabulary writes via MCP"
                checked={s.mcpAllowWrites}
                onChange={(v) => save({ mcpAllowWrites: v })}
              />
            </span>
          </div>
        </div>
      </section>

      <section className="section">
        <div className="section__head">
          <h2>Policy Audit Log</h2>
          <button className="btn btn--ghost btn--sm" onClick={reloadAudit}>
            Refresh
          </button>
        </div>
        {audit.status === "ok" && audit.data.length === 0 && (
          <div className="field__hint">No tool policy events recorded yet.</div>
        )}
        {audit.status === "ok" && audit.data.length > 0 && (
          <div className="list">
            {audit.data.slice(0, 12).map((row: AuditRecord, i) => (
              <div key={`${row.createdAt}-${row.argsSha256}-${i}`} className="row">
                <div className="row__top">
                  <span className="row__main">
                    <code>{row.toolName}</code> — {row.decision}
                  </span>
                  <span className="field__hint">{row.createdAt.slice(0, 19).replace("T", " ")}</span>
                </div>
                <div className="field__hint">
                  {row.reason} · args <code>{row.argsSha256.slice(0, 12)}</code>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>
    </>
  );
}

export function Assistant() {
  const [settings] = useCore(() => core.getSettings(), []);

  return (
    <div className="page">
      <div className="page__head">
        <h1>Assistant &amp; MCP</h1>
        <p className="sub">Local voice assistant and MCP server.</p>
      </div>
      <Gate q={settings}>{(s) => <AssistantView initialSettings={s} />}</Gate>
    </div>
  );
}
