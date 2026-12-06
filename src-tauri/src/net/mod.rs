//! The single network egress point (principles "Offline mode", security.md §2). Deny-by-default:
//! offline mode blocks all remote hosts; loopback endpoints (127.0.0.1 / localhost / ::1) are
//! allowed for local LLM / local services. Remote downloads require offline_mode = false AND an
//! allowlisted host.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};
use thiserror::Error;
use url::Url;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum NetError {
    #[error("offline mode is enabled; network egress blocked")]
    OfflineBlocked,
    #[error("host not allowlisted: {0}")]
    NotAllowlisted(String),
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    #[error("unsupported URL scheme: {0}")]
    UnsupportedScheme(String),
    #[error("download cancelled")]
    Cancelled,
    #[error("network request failed: {0}")]
    Request(String),
    #[error("integrity verification failed: {0}")]
    Integrity(String),
    #[error("I/O error: {0}")]
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedUrl {
    pub url: Url,
    pub host: String,
    pub is_loopback: bool,
}

pub fn is_loopback_host(host: &str) -> bool {
    let clean = host.trim_matches(['[', ']']);
    clean.eq_ignore_ascii_case("localhost") || clean == "127.0.0.1" || clean == "::1"
}

/// Gate every outbound request by host + allowlist.
pub fn guard_egress(offline_mode: bool, host: &str, allowlist: &[&str]) -> Result<(), NetError> {
    if offline_mode {
        return Err(NetError::OfflineBlocked);
    }
    if !allowlist.iter().any(|a| a.eq_ignore_ascii_case(host)) {
        return Err(NetError::NotAllowlisted(host.to_string()));
    }
    Ok(())
}

/// Gate an arbitrary HTTP/HTTPS URL. Loopback hosts are allowed when `allow_loopback` is true
/// (even in offline mode, for local Ollama/llama.cpp). Remote hosts require `offline_mode = false`
/// and either `allowlist` match or `allow_any_remote = true` (explicitly opted-in remote LLM).
pub fn guard_url(
    offline_mode: bool,
    raw_url: &str,
    allow_loopback: bool,
    allowlist: &[&str],
    allow_any_remote: bool,
) -> Result<ValidatedUrl, NetError> {
    let url = Url::parse(raw_url.trim()).map_err(|e| NetError::InvalidUrl(e.to_string()))?;
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(NetError::UnsupportedScheme(scheme.to_string()));
    }
    let host = url
        .host_str()
        .ok_or_else(|| NetError::InvalidUrl("URL has no host".into()))?
        .to_string();
    let loopback = is_loopback_host(&host);
    if loopback {
        if !allow_loopback {
            return Err(NetError::NotAllowlisted(host));
        }
        return Ok(ValidatedUrl {
            url,
            host,
            is_loopback: true,
        });
    }
    if offline_mode {
        return Err(NetError::OfflineBlocked);
    }
    if !allow_any_remote && !allowlist.iter().any(|a| host_matches(&host, a)) {
        return Err(NetError::NotAllowlisted(host));
    }
    if scheme != "https" {
        return Err(NetError::UnsupportedScheme(format!(
            "remote host requires https (got {scheme})"
        )));
    }
    Ok(ValidatedUrl {
        url,
        host,
        is_loopback: false,
    })
}

fn host_matches(host: &str, pattern: &str) -> bool {
    if let Some(suffix) = pattern.strip_prefix("*.") {
        host.eq_ignore_ascii_case(suffix)
            || host
                .to_ascii_lowercase()
                .ends_with(&format!(".{}", suffix.to_ascii_lowercase()))
    } else {
        host.eq_ignore_ascii_case(pattern)
    }
}

/// Hosts permitted for consented model & dictionary downloads (including Hugging Face CDN redirects).
pub const MODEL_DOWNLOAD_HOSTS: &[&str] = &[
    "huggingface.co",
    "*.huggingface.co",
    "*.hf.co",
    "cas-bridge.xethub.hf.co",
];

/// Download a file over HTTPS to `dest` via a temporary `.part` file, verifying size (if known) and
/// SHA-256 (if provided) before moving it into place. Enforces `offline_mode` and `allowlist`.
pub fn download_file_verified(
    offline_mode: bool,
    url_str: &str,
    dest: &Path,
    expected_size: Option<u64>,
    expected_sha256: Option<&str>,
    max_bytes: u64,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<String, NetError> {
    let validated = guard_url(offline_mode, url_str, false, MODEL_DOWNLOAD_HOSTS, false)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(NetError::Cancelled);
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| NetError::Io(e.to_string()))?;
    }
    let part = dest.with_extension("part");
    let _ = std::fs::remove_file(&part);

    // WinHTTP follows redirects itself; the URL it ended up at must pass the same allowlist.
    let check_final = |final_url: &str| {
        guard_url(offline_mode, final_url, false, MODEL_DOWNLOAD_HOSTS, false)
            .map(|_| ())
            .map_err(|e| NetError::Request(format!("download was redirected to a host that is not allowed ({e})")))
    };
    let res = stream_https_to_file(&validated.url, &part, max_bytes, cancel, &check_final, on_progress);
    let (written, sha_hex) = match res {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };

    if let Some(exp) = expected_size {
        if written != exp {
            let _ = std::fs::remove_file(&part);
            return Err(NetError::Integrity(format!(
                "size mismatch: expected {exp} bytes, got {written}"
            )));
        }
    }
    if let Some(exp_hash) = expected_sha256 {
        if !sha_hex.eq_ignore_ascii_case(exp_hash) {
            let _ = std::fs::remove_file(&part);
            return Err(NetError::Integrity(format!(
                "SHA-256 mismatch: expected {exp_hash}, got {sha_hex}"
            )));
        }
    }
    // rename replaces an existing file atomically on every platform; deleting first would lose a
    // working model if the rename then failed (e.g. the file is open in the speech engine).
    std::fs::rename(&part, dest).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        NetError::Io(e.to_string())
    })?;
    Ok(sha_hex)
}

#[cfg(windows)]
fn stream_https_to_file(
    url: &Url,
    part_path: &Path,
    max_bytes: u64,
    cancel: &AtomicBool,
    check_final_url: &dyn Fn(&str) -> Result<(), NetError>,
    on_progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(u64, String), NetError> {
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpQueryOption, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_URL, WINHTTP_QUERY_CONTENT_LENGTH,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let host = url.host_str().ok_or_else(|| NetError::InvalidUrl("missing host".into()))?;
    let port = url.port_or_known_default().unwrap_or(443);
    let mut path_and_query = url.path().to_string();
    if let Some(q) = url.query() {
        path_and_query.push('?');
        path_and_query.push_str(q);
    }

    unsafe {
        let agent = wide("Voxelle/0.1");
        let h_session = Handle(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if h_session.0.is_null() {
            return Err(NetError::Request("WinHttpOpen failed".into()));
        }

        let w_host = wide(host);
        let h_connect = Handle(WinHttpConnect(h_session.0, PCWSTR(w_host.as_ptr()), port, 0));
        if h_connect.0.is_null() {
            return Err(NetError::Request("WinHttpConnect failed".into()));
        }

        let w_get = wide("GET");
        let w_path = wide(&path_and_query);
        let h_req = Handle(WinHttpOpenRequest(
            h_connect.0,
            PCWSTR(w_get.as_ptr()),
            PCWSTR(w_path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if h_req.0.is_null() {
            return Err(NetError::Request("WinHttpOpenRequest failed".into()));
        }

        WinHttpSendRequest(h_req.0, None, None, 0, 0, 0)
            .map_err(|e| NetError::Request(format!("WinHttpSendRequest: {e}")))?;
        WinHttpReceiveResponse(h_req.0, std::ptr::null_mut())
            .map_err(|e| NetError::Request(format!("WinHttpReceiveResponse: {e}")))?;

        let mut url_buf = vec![0u16; 4096];
        let mut url_len = (url_buf.len() * 2) as u32;
        WinHttpQueryOption(h_req.0, WINHTTP_OPTION_URL, Some(url_buf.as_mut_ptr().cast()), &mut url_len)
            .map_err(|e| NetError::Request(format!("could not read the final download URL: {e}")))?;
        let final_url = String::from_utf16_lossy(&url_buf[..(url_len as usize / 2).min(url_buf.len())]);
        check_final_url(final_url.trim_end_matches('\0'))?;

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            h_req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        );
        // WinHTTP follows redirects itself, so anything but 2xx here (including 0 when the status
        // could not be read) means the body is not the file.
        if !(200..300).contains(&status) {
            return Err(NetError::Request(format!("HTTP {status}")));
        }

        let mut content_len: u32 = 0;
        let mut cl_len = std::mem::size_of::<u32>() as u32;
        let total = if WinHttpQueryHeaders(
            h_req.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut content_len as *mut u32).cast()),
            &mut cl_len,
            std::ptr::null_mut(),
        )
        .is_ok()
        {
            Some(content_len as u64)
        } else {
            None
        };

        let mut file = File::create(part_path).map_err(|e| NetError::Io(e.to_string()))?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut total_written = 0u64;

        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(NetError::Cancelled);
            }
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(h_req.0, &mut avail)
                .map_err(|e| NetError::Request(format!("WinHttpQueryDataAvailable: {e}")))?;
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(buf.len()) as u32;
            let mut read: u32 = 0;
            WinHttpReadData(h_req.0, buf.as_mut_ptr().cast(), to_read, &mut read)
                .map_err(|e| NetError::Request(format!("WinHttpReadData: {e}")))?;
            if read == 0 {
                break;
            }
            total_written += read as u64;
            if total_written > max_bytes {
                return Err(NetError::Integrity(format!(
                    "download exceeded max size limit ({max_bytes} bytes)"
                )));
            }
            let chunk = &buf[..read as usize];
            file.write_all(chunk).map_err(|e| NetError::Io(e.to_string()))?;
            hasher.update(chunk);
            on_progress(total_written, total);
        }
        file.flush().map_err(|e| NetError::Io(e.to_string()))?;
        let sha_hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
        Ok((total_written, sha_hex))
    }
}

#[cfg(not(windows))]
fn stream_https_to_file(
    _url: &Url,
    _part_path: &Path,
    _max_bytes: u64,
    _cancel: &AtomicBool,
    _check_final_url: &dyn Fn(&str) -> Result<(), NetError>,
    _on_progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(u64, String), NetError> {
    Err(NetError::Request(
        "HTTPS streaming downloader is implemented for Windows WinHTTP; drop .bin models into the model folder on this OS.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_blocks_even_allowlisted_hosts() {
        assert_eq!(
            guard_egress(true, "huggingface.co", &["huggingface.co"]),
            Err(NetError::OfflineBlocked)
        );
    }

    #[test]
    fn model_download_redirect_targets_are_allowlisted() {
        for ok in [
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin",
            "https://cdn-lfs.huggingface.co/repos/x/y",
            "https://cdn-lfs-us-1.hf.co/repos/x/y",
            "https://cas-bridge.xethub.hf.co/xet-bridge-us/x",
        ] {
            assert!(guard_url(false, ok, false, MODEL_DOWNLOAD_HOSTS, false).is_ok(), "{ok}");
        }
        for bad in ["https://evil.test/ggml-base.bin", "http://cdn-lfs.huggingface.co/x", "https://huggingface.co.evil.test/x"] {
            assert!(guard_url(false, bad, false, MODEL_DOWNLOAD_HOSTS, false).is_err(), "{bad}");
        }
    }

    #[test]
    fn online_requires_allowlist() {
        assert_eq!(
            guard_egress(false, "evil.test", &["huggingface.co"]),
            Err(NetError::NotAllowlisted("evil.test".into()))
        );
        assert!(guard_egress(false, "huggingface.co", &["huggingface.co"]).is_ok());
    }

    #[test]
    fn guard_url_allows_loopback_even_offline_and_blocks_remote_when_offline() {
        assert!(guard_url(true, "http://127.0.0.1:11434/api/chat", true, &[], false).is_ok());
        assert!(guard_url(true, "http://localhost:8080/v1/chat/completions", true, &[], false).is_ok());
        assert_eq!(
            guard_url(true, "https://huggingface.co/model.bin", false, MODEL_DOWNLOAD_HOSTS, false),
            Err(NetError::OfflineBlocked)
        );
        assert_eq!(
            guard_url(false, "https://evil.test/x.bin", false, MODEL_DOWNLOAD_HOSTS, false),
            Err(NetError::NotAllowlisted("evil.test".into()))
        );
        assert!(guard_url(
            false,
            "https://cdn-lfs.huggingface.co/repos/x.bin",
            false,
            MODEL_DOWNLOAD_HOSTS,
            false
        )
        .is_ok());
    }

    #[test]
    fn guard_url_requires_https_for_remote_hosts() {
        assert!(matches!(
            guard_url(false, "http://huggingface.co/x.bin", false, MODEL_DOWNLOAD_HOSTS, false),
            Err(NetError::UnsupportedScheme(_))
        ));
    }
}
