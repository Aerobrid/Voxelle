import { useState } from "react";
import { core } from "../ipc/bridge";
import type { Snippet } from "../ipc/types";
import { errorText, useCore } from "../state/useCore";
import { Gate } from "../components/Gate";
import { Switch } from "../components/Switch";
import { toast } from "../state/store";
import { IconCopy, IconPencil, IconTrash } from "../components/Icons";

export function Snippets() {
  const [q, reload] = useCore(() => core.listSnippets(), []);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [trigger, setTrigger] = useState("");
  const [expansion, setExpansion] = useState("");
  const [query, setQuery] = useState("");
  const [saving, setSaving] = useState(false);

  const resetForm = () => {
    setEditingId(null);
    setTrigger("");
    setExpansion("");
  };

  const save = () => {
    if (saving) return;
    if (!trigger.trim() || !expansion.trim()) {
      toast("Enter both a trigger phrase and replacement text.", "error");
      return;
    }
    setSaving(true);
    const keepEnabled =
      editingId && q.status === "ok"
        ? (q.data.find((s) => s.id === editingId)?.enabled ?? true)
        : true;
    core.upsertSnippet(editingId, trigger.trim(), expansion.trim(), keepEnabled).then(
      () => {
        setSaving(false);
        toast(editingId ? "Snippet updated." : "Snippet saved.");
        resetForm();
        reload();
      },
      (e) => {
        setSaving(false);
        toast(errorText(e), "error");
      },
    );
  };

  const startEdit = (s: Snippet) => {
    setEditingId(s.id);
    setTrigger(s.trigger);
    setExpansion(s.expansion);
  };

  const toggle = (s: Snippet, enabled: boolean) => {
    core.upsertSnippet(s.id, s.trigger, s.expansion, enabled).then(
      () => reload(),
      (e) => toast(errorText(e), "error"),
    );
  };

  const remove = (id: string) => {
    core.deleteSnippet(id).then(
      () => {
        if (editingId === id) resetForm();
        toast("Snippet deleted.");
        reload();
      },
      (e) => toast(errorText(e), "error"),
    );
  };

  return (
    <div className="page">
      <div className="page__head">
        <h1>Snippets</h1>
        <p className="sub">
          Save text you type often: an email, intro, or prompt — then say the phrase to drop it in instantly.
        </p>
      </div>

      <div className="group" style={{ marginBottom: 18 }}>
        <div className="field">
          <span className="field__label">
            <span>Voice trigger</span>
            <span className="field__hint">Say this phrase alone or inside a sentence</span>
          </span>
          <span className="field__control" style={{ flex: "1 1 240px", maxWidth: 340 }}>
            <input
              className="input"
              placeholder="e.g., my email address"
              value={trigger}
              onChange={(e) => setTrigger(e.target.value)}
              aria-label="Voice trigger"
            />
          </span>
        </div>
        <div className="field" style={{ alignItems: "flex-start" }}>
          <span className="field__label" style={{ paddingTop: 6 }}>
            <span>Expansion text</span>
            <span className="field__hint">Inserted verbatim when the trigger is recognized</span>
          </span>
          <span className="field__control" style={{ flex: "1 1 280px", maxWidth: 420 }}>
            <textarea
              className="input"
              rows={3}
              style={{ width: "100%", resize: "vertical", minHeight: 72 }}
              placeholder="Text, link, or prompt to insert…"
              value={expansion}
              onChange={(e) => setExpansion(e.target.value)}
              aria-label="Expansion text"
            />
          </span>
        </div>
        <div className="field">
          <span className="field__label">
            <span className="faint small">
              {editingId ? "Editing existing snippet" : "Works locally with or without AI cleanup"}
            </span>
          </span>
          <span className="field__control">
            {editingId && (
              <button className="btn btn--ghost btn--sm" onClick={resetForm}>
                Cancel
              </button>
            )}
            <button className="btn btn--primary btn--sm" disabled={saving} onClick={save}>
              {saving ? "Saving…" : editingId ? "Save changes" : "Add snippet"}
            </button>
          </span>
        </div>
      </div>

      <Gate q={q}>
        {(items) => {
          if (items.length === 0) {
            return <div className="empty">No snippets yet. Add one above to expand spoken shortcuts automatically.</div>;
          }
          const needle = query.trim().toLowerCase();
          const shown = needle
            ? items.filter(
                (s) =>
                  s.trigger.toLowerCase().includes(needle) ||
                  s.expansion.toLowerCase().includes(needle),
              )
            : items;
          return (
            <>
              <input
                className="input search"
                style={{ marginBottom: 14 }}
                placeholder="Search snippets"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                aria-label="Search snippets"
              />
              {shown.length === 0 && (
                <p className="faint" style={{ marginTop: 18 }}>
                  No matches for “{query}”.
                </p>
              )}
              {shown.map((s) => (
                <div className="card" key={s.id} style={{ opacity: s.enabled ? 1 : 0.6 }}>
                  <div className="row-between" style={{ alignItems: "flex-start", gap: 12 }}>
                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                        <span style={{ fontWeight: 600 }}>{s.trigger}</span>
                        <span className="faint small">→</span>
                      </div>
                      <p
                        className="muted small"
                        style={{
                          margin: "6px 0 0",
                          whiteSpace: "pre-wrap",
                          wordBreak: "break-word",
                          lineHeight: 1.45,
                        }}
                      >
                        {s.expansion}
                      </p>
                    </div>
                    <div className="actions" style={{ alignItems: "center", flexShrink: 0 }}>
                      <Switch
                        label={`Enable ${s.trigger}`}
                        checked={s.enabled}
                        onChange={(v) => toggle(s, v)}
                      />
                      <button
                        className="icon-btn"
                        title="Copy text"
                        aria-label="Copy text"
                        onClick={() =>
                          core
                            .copyText(s.expansion)
                            .then(() => toast("Copied expansion."), (e) => toast(errorText(e), "error"))
                        }
                      >
                        <IconCopy />
                      </button>
                      <button
                        className="icon-btn"
                        title="Edit"
                        aria-label="Edit"
                        onClick={() => startEdit(s)}
                      >
                        <IconPencil />
                      </button>
                      <button
                        className="icon-btn"
                        title="Delete"
                        aria-label="Delete"
                        onClick={() => remove(s.id)}
                      >
                        <IconTrash />
                      </button>
                    </div>
                  </div>
                </div>
              ))}
            </>
          );
        }}
      </Gate>
    </div>
  );
}
