import { useState } from "react";
import { core } from "../ipc/bridge";
import type { DictionaryEntry } from "../ipc/types";
import { errorText, useCore } from "../state/useCore";
import { Gate } from "../components/Gate";
import { Switch } from "../components/Switch";
import { toast } from "../state/store";
import { IconPencil, IconTrash } from "../components/Icons";

export function Dictionary() {
  const [q, reload] = useCore(() => core.listDictionaryEntries(), []);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [term, setTerm] = useState("");
  const [spoken, setSpoken] = useState("");
  const [query, setQuery] = useState("");
  const [saving, setSaving] = useState(false);

  const resetForm = () => {
    setEditingId(null);
    setTerm("");
    setSpoken("");
  };

  const save = () => {
    if (saving) return;
    if (!term.trim()) {
      toast("Enter the target spelling or phrase.", "error");
      return;
    }
    setSaving(true);
    const keepEnabled =
      editingId && q.status === "ok"
        ? (q.data.find((d) => d.id === editingId)?.enabled ?? true)
        : true;
    core.upsertDictionaryEntry(editingId, spoken.trim(), term.trim(), keepEnabled).then(
      () => {
        setSaving(false);
        toast(editingId ? "Entry updated." : "Added to Dictionary.");
        resetForm();
        reload();
      },
      (e) => {
        setSaving(false);
        toast(errorText(e), "error");
      },
    );
  };

  const startEdit = (d: DictionaryEntry) => {
    setEditingId(d.id);
    setTerm(d.term);
    setSpoken(d.spoken);
  };

  const toggle = (d: DictionaryEntry, enabled: boolean) => {
    core.upsertDictionaryEntry(d.id, d.spoken, d.term, enabled).then(
      () => reload(),
      (e) => toast(errorText(e), "error"),
    );
  };

  const remove = (id: string) => {
    core.deleteDictionaryEntry(id).then(
      () => {
        if (editingId === id) resetForm();
        toast("Removed from Dictionary.");
        reload();
      },
      (e) => toast(errorText(e), "error"),
    );
  };

  return (
    <div className="page">
      <div className="page__head">
        <h1>Dictionary</h1>
        <p className="sub">
          Teach Voxelle uncommon names, jargon, and shorthand replacements so every dictation spells them your way.
        </p>
      </div>

      <div className="group" style={{ marginBottom: 18 }}>
        <div className="field">
          <span className="field__label">
            <span>Spell it like this</span>
            <span className="field__hint">Exact name, product term, or expanded phrase you want in text</span>
          </span>
          <span className="field__control" style={{ flex: "1 1 240px", maxWidth: 340 }}>
            <input
              className="input"
              placeholder="e.g., PostgreSQL, Maya Lin, or by the way"
              value={term}
              onChange={(e) => setTerm(e.target.value)}
              aria-label="Spell it like this"
            />
          </span>
        </div>
        <div className="field">
          <span className="field__label">
            <span>Replace when I say (optional)</span>
            <span className="field__hint">
              Leave blank to guide speech recognition for that spelling; set a trigger to swap shorthand like “btw”
            </span>
          </span>
          <span className="field__control" style={{ flex: "1 1 240px", maxWidth: 340 }}>
            <input
              className="input"
              placeholder="Optional: e.g., btw or postgres"
              value={spoken}
              onChange={(e) => setSpoken(e.target.value)}
              aria-label="Replace when I say"
            />
          </span>
        </div>
        <div className="field">
          <span className="field__label">
            <span className="faint small">
              {editingId ? "Editing entry" : "Unlike Snippets (full text blocks), Dictionary fixes individual words and spellings"}
            </span>
          </span>
          <span className="field__control">
            {editingId && (
              <button className="btn btn--ghost btn--sm" onClick={resetForm}>
                Cancel
              </button>
            )}
            <button className="btn btn--primary btn--sm" disabled={saving} onClick={save}>
              {saving ? "Saving…" : editingId ? "Save changes" : "Add entry"}
            </button>
          </span>
        </div>
      </div>

      <Gate q={q}>
        {(items) => {
          if (items.length === 0) {
            return (
              <div className="empty">
                No custom words yet. Add a standalone term (like a teammate’s name) or a spoken shortcut above.
              </div>
            );
          }
          const needle = query.trim().toLowerCase();
          const shown = needle
            ? items.filter(
                (d) =>
                  d.term.toLowerCase().includes(needle) ||
                  d.spoken.toLowerCase().includes(needle),
              )
            : items;
          return (
            <>
              <input
                className="input search"
                style={{ marginBottom: 14 }}
                placeholder="Search dictionary"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                aria-label="Search dictionary"
              />
              {shown.length === 0 && (
                <p className="faint" style={{ marginTop: 18 }}>
                  No matches for “{query}”.
                </p>
              )}
              <div className="group">
                {shown.map((d) => (
                  <div className="field" key={d.id} style={{ opacity: d.enabled ? 1 : 0.6 }}>
                    <span className="field__label">
                      <span style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                        {d.spoken ? (
                          <>
                            <span className="muted">{d.spoken}</span>
                            <span className="faint small">→</span>
                            <span style={{ fontWeight: 600 }}>{d.term}</span>
                            <span className="tag">shortcut</span>
                          </>
                        ) : (
                          <>
                            <span style={{ fontWeight: 600 }}>{d.term}</span>
                            <span className="tag">spelling</span>
                          </>
                        )}
                      </span>
                    </span>
                    <span className="field__control">
                      <Switch
                        label={`Enable ${d.term}`}
                        checked={d.enabled}
                        onChange={(v) => toggle(d, v)}
                      />
                      <button
                        className="icon-btn"
                        title="Edit"
                        aria-label="Edit"
                        onClick={() => startEdit(d)}
                      >
                        <IconPencil />
                      </button>
                      <button
                        className="icon-btn"
                        title="Delete"
                        aria-label="Delete"
                        onClick={() => remove(d.id)}
                      >
                        <IconTrash />
                      </button>
                    </span>
                  </div>
                ))}
              </div>
            </>
          );
        }}
      </Gate>
    </div>
  );
}
