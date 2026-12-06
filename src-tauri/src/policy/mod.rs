//! P4 / Security Policy Engine (docs/01-security.md).
//! Deny-by-default authorization boundary for all assistant and MCP tool calls:
//! - Explicit schema + risk tier per tool
//! - Single-use, time-limited, argument-hash-bound approvals
//! - Canonical path allowlisting (blocks DB, config, secrets, symlinks/traversal)
//! - Per-request call and output-size caps
//! - Local audit log (tool name + SHA-256 of args + decision + timestamp; never raw content)

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::storage::db::AuditRecord;
use crate::storage::Store;

pub const MAX_TOOL_CALLS_PER_TURN: usize = 5;
pub const MAX_TOOL_OUTPUT_BYTES: usize = 32 * 1024;
pub const APPROVAL_TTL: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RiskTier {
    Read,
    Write,
    Destructive,
    External,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub token: String,
    pub tool_name: String,
    pub args: serde_json::Value,
    pub args_hash: String,
    /// Exact code-rendered summary of the real parsed arguments (never model-written prose).
    pub rendered_args: String,
    pub risk: RiskTier,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    Allow,
    Deny(String),
    NeedsApproval {
        token: String,
        args_hash: String,
        rendered_args: String,
        risk: RiskTier,
    },
}

struct PendingApproval {
    tool_name: String,
    args_hash: String,
    expires_at: Instant,
}

pub struct PolicyEngine {
    pending: Mutex<HashMap<String, PendingApproval>>,
    counter: std::sync::atomic::AtomicU64,
}

impl Default for PolicyEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PolicyEngine {
    pub fn new() -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
            counter: std::sync::atomic::AtomicU64::new(1),
        }
    }

    pub fn tool_risk(tool_name: &str) -> Option<RiskTier> {
        match tool_name {
            "search_transcripts"
            | "get_transcript"
            | "search_vocabulary"
            | "get_word_details"
            | "get_speech_coach_summary"
            | "list_approved_folders"
            | "read_approved_file" => Some(RiskTier::Read),
            "save_vocabulary_word" => Some(RiskTier::Write),
            _ => None, // deny-by-default: unregistered tools do not exist
        }
    }

    pub fn hash_args(tool_name: &str, args: &serde_json::Value) -> String {
        let canonical = serde_json::to_string(args).unwrap_or_default();
        let mut h = Sha256::new();
        h.update(tool_name.as_bytes());
        h.update(b"\n");
        h.update(canonical.as_bytes());
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    fn issue_token(&self, tool_name: &str, args_hash: &str) -> String {
        let seq = self.counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let raw = format!(
            "ap-{}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
            seq
        );
        let mut guard = self.pending.lock().unwrap();
        let now = Instant::now();
        guard.retain(|_, v| v.expires_at > now);
        guard.insert(
            raw.clone(),
            PendingApproval {
                tool_name: tool_name.to_string(),
                args_hash: args_hash.to_string(),
                expires_at: now + APPROVAL_TTL,
            },
        );
        raw
    }

    /// Consume a single-use approval token bound to the exact `(tool_name, args)` hash.
    pub fn consume_approval(&self, token: &str, tool_name: &str, args: &serde_json::Value) -> bool {
        let expected_hash = Self::hash_args(tool_name, args);
        let mut guard = self.pending.lock().unwrap();
        let Some(entry) = guard.remove(token) else {
            return false;
        };
        entry.expires_at > Instant::now()
            && entry.tool_name == tool_name
            && entry.args_hash == expected_hash
    }

    /// Authorize a tool call. Never trusts model-supplied consent flags inside `args`.
    pub fn authorize(
        &self,
        store: &Store,
        tool_name: &str,
        args: &serde_json::Value,
        approval_token: Option<&str>,
        allow_auto_writes: bool,
    ) -> PolicyDecision {
        let args_hash = Self::hash_args(tool_name, args);
        let Some(risk) = Self::tool_risk(tool_name) else {
            let reason = format!("unregistered or forbidden tool '{tool_name}'");
            self.log(store, tool_name, &args_hash, "deny", &reason);
            return PolicyDecision::Deny(reason);
        };

        if let Some(tok) = approval_token {
            if self.consume_approval(tok, tool_name, args) {
                self.log(store, tool_name, &args_hash, "approved", "single-use token verified");
                return PolicyDecision::Allow;
            }
            let reason = "invalid, expired, or argument-mismatched approval token".to_string();
            self.log(store, tool_name, &args_hash, "deny", &reason);
            return PolicyDecision::Deny(reason);
        }

        match risk {
            RiskTier::Read => {
                self.log(store, tool_name, &args_hash, "allow", "read-only tool");
                PolicyDecision::Allow
            }
            RiskTier::Write if allow_auto_writes => {
                self.log(store, tool_name, &args_hash, "allow", "explicitly enabled write scope");
                PolicyDecision::Allow
            }
            RiskTier::Write | RiskTier::Destructive | RiskTier::External => {
                let rendered = render_args_for_ui(tool_name, args);
                let token = self.issue_token(tool_name, &args_hash);
                self.log(store, tool_name, &args_hash, "approval_required", "explicit user approval required");
                PolicyDecision::NeedsApproval {
                    token,
                    args_hash,
                    rendered_args: rendered,
                    risk,
                }
            }
        }
    }

    fn log(&self, store: &Store, tool_name: &str, args_hash: &str, decision: &str, reason: &str) {
        let _ = store.append_audit_log(&AuditRecord {
            created_at: chrono::Utc::now().to_rfc3339(),
            tool_name: tool_name.to_string(),
            args_sha256: args_hash.to_string(),
            decision: decision.to_string(),
            reason: reason.to_string(),
        });
    }
}

fn render_args_for_ui(tool_name: &str, args: &serde_json::Value) -> String {
    let pretty = serde_json::to_string_pretty(args).unwrap_or_else(|_| "{}".into());
    format!("{tool_name} {pretty}")
}

/// Sensitive filenames / directories tools may NEVER touch even inside an approved root.
pub fn is_forbidden_path(canon: &Path, forbidden_roots: &[PathBuf]) -> bool {
    // Matched per path component, so "project.environment.txt" or "awsome/" are not caught.
    const EXACT: &[&str] = &[".ssh", ".gnupg", ".aws", "settings.local.json"];
    // Prefixes cover variants: ".env.local", "id_rsa.pub", "voxelle.db-wal".
    const PREFIX: &[&str] = &[".env", "id_rsa", "id_ed25519", "voxelle.db"];
    let forbidden_component = canon.components().any(|c| {
        let name = c.as_os_str().to_string_lossy().to_ascii_lowercase();
        EXACT.contains(&name.as_str()) || PREFIX.iter().any(|p| name.starts_with(p))
    });
    if forbidden_component {
        return true;
    }
    forbidden_roots.iter().any(|root| {
        std::fs::canonicalize(root)
            .map(|r| canon.starts_with(&r))
            .unwrap_or(false)
    })
}

/// Canonicalize `requested` and verify it sits inside one of `approved_roots` and is not a
/// forbidden app/secret file (security.md §2).
pub fn resolve_approved_path(
    requested: &str,
    approved_roots: &[String],
    forbidden_roots: &[PathBuf],
) -> Result<PathBuf, String> {
    if requested.trim().is_empty() {
        return Err("path is empty".into());
    }
    if approved_roots.is_empty() {
        return Err("no folders or files have been approved in Assistant & MCP".into());
    }
    // The path is model-chosen. Resolving it touches the OS (a UNC or WebDAV path makes Windows
    // contact that host), so it must lexically sit inside an approved root before any I/O, and
    // every refusal reads the same so the model cannot probe which files exist.
    const DENIED: &str = "path is not inside an approved folder or file, or cannot be read";
    let lexical = lexical_normalize(Path::new(requested.trim())).ok_or(DENIED)?;
    if !approved_roots.iter().any(|root| {
        lexical_normalize(Path::new(root.trim())).is_some_and(|r| lexically_within(&lexical, &r))
    }) {
        return Err(DENIED.into());
    }
    let canon = std::fs::canonicalize(&lexical).map_err(|_| DENIED.to_string())?;
    if is_forbidden_path(&canon, forbidden_roots) {
        return Err(DENIED.into());
    }
    let inside = approved_roots.iter().any(|root| {
        std::fs::canonicalize(root.trim())
            .map(|r| (r.is_dir() && canon.starts_with(&r)) || (r.is_file() && canon == r))
            .unwrap_or(false)
    });
    if !inside {
        return Err(DENIED.into());
    }
    if !canon.is_file() {
        return Err("path is not a regular file".into());
    }
    Ok(canon)
}

/// Resolve `.` and `..` without touching the filesystem. Only absolute paths are accepted;
/// device and verbatim prefixes (`\\.\`, `\\?\`) and NTFS alternate streams (`file:stream`) are
/// refused.
fn lexical_normalize(p: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let raw = p.to_string_lossy();
    if raw.starts_with(r"\\.\") || raw.starts_with(r"\\?\") || raw.starts_with("//./") || raw.starts_with("//?/") {
        return None;
    }
    if !p.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    let mut depth = 0usize;
    for c in p.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => out.push(c.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return None;
                }
                out.pop();
                depth -= 1;
            }
            Component::Normal(s) => {
                if s.to_string_lossy().contains(':') {
                    return None;
                }
                out.push(s);
                depth += 1;
            }
        }
    }
    Some(out)
}

/// `path` equals `root` or lies under it, compared component-wise (case-insensitively on Windows).
fn lexically_within(path: &Path, root: &Path) -> bool {
    let key = |c: std::path::Component| {
        let s = c.as_os_str().to_string_lossy().replace('/', "\\");
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    let mut p = path.components();
    root.components().all(|rc| p.next().map(key) == Some(key(rc)))
}

/// Validate a user-entered folder or file path before adding it to `approved_folders`.
/// Rejects nonexistent paths and sensitive/app-internal paths, and returns a clean path string.
pub fn validate_approved_entry(raw: &str, forbidden_roots: &[PathBuf]) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a folder or file path.".into());
    }
    let canon = std::fs::canonicalize(trimmed)
        .map_err(|_| format!("Path does not exist or cannot be accessed: {trimmed}"))?;
    if !canon.is_dir() && !canon.is_file() {
        return Err("Path must be an existing folder or regular file.".into());
    }
    if is_forbidden_path(&canon, forbidden_roots) {
        return Err("Sensitive or app-internal paths cannot be approved.".into());
    }
    let display = canon.to_string_lossy();
    let cleaned = if let Some(unc) = display.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(local) = display.strip_prefix(r"\\?\") {
        local.to_string()
    } else {
        display.into_owned()
    };
    Ok(cleaned)
}

pub fn cap_output(mut s: String) -> String {
    if s.len() > MAX_TOOL_OUTPUT_BYTES {
        let mut end = MAX_TOOL_OUTPUT_BYTES;
        while !s.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        s.truncate(end);
        s.push_str("\n...[truncated]");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unregistered_and_dangerous_tools_are_denied_and_logged() {
        let store = Store::open_in_memory().unwrap();
        let policy = PolicyEngine::new();
        for bad in ["shell", "exec", "http_post", "read_arbitrary_file", "screenshot"] {
            let dec = policy.authorize(&store, bad, &serde_json::json!({"cmd":"rm -rf /"}), None, true);
            assert!(matches!(dec, PolicyDecision::Deny(_)), "{bad}");
        }
        let log = store.list_audit_log(10).unwrap();
        assert_eq!(log.len(), 5);
        assert!(log.iter().all(|r| r.decision == "deny"));
    }

    #[test]
    fn approvals_are_single_use_and_bound_to_exact_args_hash() {
        let store = Store::open_in_memory().unwrap();
        let policy = PolicyEngine::new();
        // Model trying to fake consent inside args is ignored.
        let benign = serde_json::json!({"word": "concise", "approved": true});
        let dec = policy.authorize(&store, "save_vocabulary_word", &benign, None, false);
        let token = match dec {
            PolicyDecision::NeedsApproval { token, .. } => token,
            other => panic!("expected NeedsApproval, got {other:?}"),
        };

        // Tampered arguments with the same token MUST be rejected.
        let tampered = serde_json::json!({"word": "evil_payload", "approved": true});
        assert!(matches!(
            policy.authorize(&store, "save_vocabulary_word", &tampered, Some(&token), false),
            PolicyDecision::Deny(_)
        ));

        // Token was consumed on invalid attempt (or let's test fresh valid attempt + replay!).
        let dec2 = policy.authorize(&store, "save_vocabulary_word", &benign, None, false);
        let token2 = match dec2 {
            PolicyDecision::NeedsApproval { token, .. } => token,
            _ => panic!(),
        };
        assert_eq!(
            policy.authorize(&store, "save_vocabulary_word", &benign, Some(&token2), false),
            PolicyDecision::Allow
        );
        // Replay of the same token MUST fail (single-use).
        assert!(matches!(
            policy.authorize(&store, "save_vocabulary_word", &benign, Some(&token2), false),
            PolicyDecision::Deny(_)
        ));
    }

    #[test]
    fn forbidden_names_match_whole_components_not_substrings() {
        let no_roots: &[PathBuf] = &[];
        for blocked in [".env", ".env.local", "id_rsa.pub", "voxelle.db-wal", ".SSH", "settings.local.json"] {
            assert!(is_forbidden_path(&Path::new("/home/u/proj").join(blocked), no_roots), "{blocked}");
        }
        assert!(is_forbidden_path(Path::new("/home/u/.aws/credentials"), no_roots));
        for allowed in ["project.environment.txt", "awsome-notes.md", "my.ssh-guide.md", "grid_rsa.txt"] {
            assert!(!is_forbidden_path(&Path::new("/home/u/proj").join(allowed), no_roots), "{allowed}");
        }
    }

    #[test]
    fn path_traversal_and_sensitive_files_are_blocked() {
        let base = std::env::temp_dir().join(format!("voxelle-policy-test-{}", std::process::id()));
        let approved = base.join("docs");
        let secret = base.join(".ssh");
        std::fs::create_dir_all(&approved).unwrap();
        std::fs::create_dir_all(&secret).unwrap();
        let good_file = approved.join("notes.txt");
        let secret_file = secret.join("id_rsa");
        let db_file = approved.join("voxelle.db");
        std::fs::write(&good_file, "ok").unwrap();
        std::fs::write(&secret_file, "SECRET_KEY").unwrap();
        std::fs::write(&db_file, "sqlite").unwrap();

        let roots = vec![approved.display().to_string()];
        // Allowed file inside approved folder
        assert!(resolve_approved_path(&good_file.display().to_string(), &roots, &[]).is_ok());
        // Traversal out of approved folder
        let escape = approved.join("..").join(".ssh").join("id_rsa");
        assert!(resolve_approved_path(&escape.display().to_string(), &roots, &[]).is_err());
        // Sensitive filename even inside approved folder
        assert!(resolve_approved_path(&db_file.display().to_string(), &roots, &[]).is_err());
        // Forbidden root (e.g. app data dir)
        assert!(resolve_approved_path(&good_file.display().to_string(), &roots, &[approved.clone()]).is_err());

        // Approved individual file works, while unapproved sibling file is blocked
        let sibling_file = base.join("sibling.txt");
        let linked_file = base.join("linked.txt");
        std::fs::write(&sibling_file, "nope").unwrap();
        std::fs::write(&linked_file, "ok").unwrap();
        let file_roots = vec![linked_file.display().to_string()];
        assert!(resolve_approved_path(&linked_file.display().to_string(), &file_roots, &[]).is_ok());
        assert!(resolve_approved_path(&sibling_file.display().to_string(), &file_roots, &[]).is_err());

        // Network, device, relative and alternate-stream paths are refused before any I/O.
        for bad in [
            r"\\evil.test\share\x.txt",
            "//evil.test/share/x.txt",
            r"\\?\UNC\evil.test\share\x.txt",
            r"\\.\pipe\voxelle",
            "notes.txt",
        ] {
            let err = resolve_approved_path(bad, &roots, &[]).unwrap_err();
            assert!(err.contains("not inside an approved"), "{bad}: {err}");
        }
        let stream = format!("{}:secret", good_file.display());
        assert!(resolve_approved_path(&stream, &roots, &[]).is_err());
        // Missing and outside files give the same answer (no existence oracle).
        let missing = approved.join("missing.txt").display().to_string();
        assert_eq!(
            resolve_approved_path(&missing, &roots, &[]),
            resolve_approved_path(&escape.display().to_string(), &roots, &[])
        );

        // Validation rejects nonexistent paths ("cc") and sensitive files, accepts valid ones.
        assert!(validate_approved_entry("cc", &[]).is_err());
        assert!(validate_approved_entry(&secret_file.display().to_string(), &[]).is_err());
        assert!(validate_approved_entry(&db_file.display().to_string(), &[]).is_err());
        assert!(validate_approved_entry(&approved.display().to_string(), &[approved.clone()]).is_err());
        assert!(validate_approved_entry(&good_file.display().to_string(), &[]).is_ok());
        assert!(validate_approved_entry(&approved.display().to_string(), &[]).is_ok());

        let _ = std::fs::remove_dir_all(base);
    }
}
