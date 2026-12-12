use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::{form_urlencoded, Host, Url};

pub const ALLOWED_REQUEST_HEADERS: &[&str] = &[
    "range",
    "if-range",
    "if-modified-since",
    "if-none-match",
    "accept",
    "accept-language",
];

pub const PROXY_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, PartialEq, Eq)]
pub enum ProxyError {
    BadRequest(&'static str),
    Unauthorized(&'static str),
    Forbidden(&'static str),
    MethodNotAllowed(&'static str),
}

impl ProxyError {
    pub fn status_code(&self) -> u16 {
        match self {
            ProxyError::BadRequest(_) => 400,
            ProxyError::Unauthorized(_) => 401,
            ProxyError::Forbidden(_) => 403,
            ProxyError::MethodNotAllowed(_) => 405,
        }
    }

    pub fn message(&self) -> &'static str {
        match self {
            ProxyError::BadRequest(msg)
            | ProxyError::Unauthorized(msg)
            | ProxyError::Forbidden(msg)
            | ProxyError::MethodNotAllowed(msg) => msg,
        }
    }
}

pub fn is_allowed_method(method: &str) -> bool {
    matches!(method, "GET" | "HEAD")
}

pub fn parse_host_list(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(|s| s.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn extract_query_param(raw_query: &str, key: &str) -> Option<String> {
    let q = raw_query.strip_prefix('?').unwrap_or(raw_query);
    if q.is_empty() {
        return None;
    }
    form_urlencoded::parse(q.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn strip_internal_query_params(raw_query: &str) -> String {
    let q = raw_query.strip_prefix('?').unwrap_or(raw_query);
    if q.is_empty() {
        return String::new();
    }
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    let mut count = 0usize;
    for (k, v) in form_urlencoded::parse(q.as_bytes()) {
        if k == "token" {
            continue;
        }
        serializer.append_pair(&k, &v);
        count += 1;
    }
    if count == 0 {
        String::new()
    } else {
        serializer.finish()
    }
}

fn normalize_candidate_url(raw: &str) -> Result<String, ProxyError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ProxyError::BadRequest("Error: No URL provided."));
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Ok(trimmed.to_string());
    }
    if lower.starts_with("https:/") {
        let rest = trimmed[7..].trim_start_matches('/');
        if rest.is_empty() {
            return Err(ProxyError::BadRequest("Error: No URL provided."));
        }
        return Ok(format!("https://{rest}"));
    }
    if lower.starts_with("http:/") {
        let rest = trimmed[6..].trim_start_matches('/');
        if rest.is_empty() {
            return Err(ProxyError::BadRequest("Error: No URL provided."));
        }
        return Ok(format!("http://{rest}"));
    }

    // If an explicit non-HTTP(S) scheme was supplied (e.g. ftp://, file://, javascript:),
    // preserve it so Url::parse + scheme validation rejects it cleanly.
    if trimmed.contains("://") {
        return Ok(trimmed.to_string());
    }
    if let Some(colon_idx) = trimmed.find(':') {
        let before_colon = &trimmed[..colon_idx];
        let is_scheme = !before_colon.is_empty()
            && before_colon
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        let after_colon = &trimmed[colon_idx + 1..];
        let port_part = after_colon.split('/').next().unwrap_or("");
        let looks_like_port = !port_part.is_empty() && port_part.chars().all(|c| c.is_ascii_digit());
        if is_scheme && !looks_like_port {
            return Ok(trimmed.to_string());
        }
    }

    Ok(format!("https://{trimmed}"))
}

pub fn parse_target_url(pathname: &str, raw_query: &str) -> Result<Url, ProxyError> {
    let candidate = if pathname == "/proxy" || pathname == "/proxy/" {
        let param = extract_query_param(raw_query, "url")
            .ok_or(ProxyError::BadRequest("Error: No URL provided."))?;
        normalize_candidate_url(&param)?
    } else if let Some(rest) = pathname.strip_prefix("/proxy/") {
        let normalized_base = normalize_candidate_url(rest)?;
        let forwarded_query = strip_internal_query_params(raw_query);
        if forwarded_query.is_empty() {
            normalized_base
        } else if normalized_base.contains('?') {
            format!("{normalized_base}&{forwarded_query}")
        } else {
            format!("{normalized_base}?{forwarded_query}")
        }
    } else {
        return Err(ProxyError::BadRequest("Error: Invalid proxy route."));
    };

    let parsed = Url::parse(&candidate)
        .map_err(|_| ProxyError::BadRequest("Error: Invalid or improperly formatted URL."))?;

    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ProxyError::BadRequest(
            "Error: Only http and https URLs are supported.",
        ));
    }

    if parsed.host().is_none() {
        return Err(ProxyError::BadRequest(
            "Error: Target URL must include a valid host.",
        ));
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ProxyError::BadRequest(
            "Error: URLs with embedded credentials are not allowed.",
        ));
    }

    Ok(parsed)
}

pub fn validate_target_host(
    url: &Url,
    allowed_hosts: &[String],
    blocked_hosts: &[String],
) -> Result<(), ProxyError> {
    let host = url
        .host()
        .ok_or(ProxyError::BadRequest("Error: Target URL has no host."))?;

    match host {
        Host::Ipv4(ip) => {
            if is_restricted_ipv4(ip) {
                return Err(ProxyError::Forbidden(
                    "Error: Access to private or reserved IP addresses is blocked.",
                ));
            }
            let ip_str = ip.to_string();
            enforce_host_lists(&ip_str, allowed_hosts, blocked_hosts)?;
        }
        Host::Ipv6(ip) => {
            if is_restricted_ipv6(ip) {
                return Err(ProxyError::Forbidden(
                    "Error: Access to private or reserved IP addresses is blocked.",
                ));
            }
            let ip_str = ip.to_string();
            enforce_host_lists(&ip_str, allowed_hosts, blocked_hosts)?;
        }
        Host::Domain(domain) => {
            let normalized = domain.trim_end_matches('.').to_ascii_lowercase();
            if normalized.is_empty()
                || normalized == "localhost"
                || normalized.ends_with(".localhost")
                || normalized.ends_with(".local")
                || normalized.ends_with(".internal")
                || normalized.ends_with(".localhost.localdomain")
            {
                return Err(ProxyError::Forbidden(
                    "Error: Access to local or internal hostnames is blocked.",
                ));
            }

            if let Ok(ip) = normalized.parse::<IpAddr>() {
                let blocked = match ip {
                    IpAddr::V4(v4) => is_restricted_ipv4(v4),
                    IpAddr::V6(v6) => is_restricted_ipv6(v6),
                };
                if blocked {
                    return Err(ProxyError::Forbidden(
                        "Error: Access to private or reserved IP addresses is blocked.",
                    ));
                }
            }

            enforce_host_lists(&normalized, allowed_hosts, blocked_hosts)?;
        }
    }

    Ok(())
}

fn host_matches(host: &str, pattern: &str) -> bool {
    host == pattern || host.ends_with(&format!(".{pattern}"))
}

fn enforce_host_lists(
    host: &str,
    allowed_hosts: &[String],
    blocked_hosts: &[String],
) -> Result<(), ProxyError> {
    if blocked_hosts.iter().any(|p| host_matches(host, p)) {
        return Err(ProxyError::Forbidden("Error: Target host is blocked."));
    }
    if !allowed_hosts.is_empty() && !allowed_hosts.iter().any(|p| host_matches(host, p)) {
        return Err(ProxyError::Forbidden(
            "Error: Target host is not on the allowlist.",
        ));
    }
    Ok(())
}

pub fn is_restricted_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0)
        || (a == 198 && (b == 18 || b == 19))
        || a >= 240
}

pub fn is_restricted_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_restricted_ipv4(v4);
    }
    if let Some(v4) = ip.to_ipv4() {
        if is_restricted_ipv4(v4) {
            return true;
        }
    }
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_unique_local()
        || ip.is_unicast_link_local()
}

pub fn derive_filename(url: &Url, upstream_cd: Option<&str>) -> String {
    if let Some(cd) = upstream_cd {
        if let Some(name) = extract_filename_from_cd(cd) {
            let clean = sanitize_filename(&name);
            if !clean.is_empty() {
                return clean;
            }
        }
    }

    if let Some(segments) = url.path_segments() {
        if let Some(last) = segments.rev().find(|s| !s.is_empty()) {
            let decoded = url::form_urlencoded::parse(format!("k={last}").as_bytes())
                .next()
                .map(|(_, v)| v.into_owned())
                .unwrap_or_else(|| last.to_string());
            let clean = sanitize_filename(&decoded);
            if !clean.is_empty() {
                return clean;
            }
        }
    }

    "download".to_string()
}

fn extract_filename_from_cd(cd: &str) -> Option<String> {
    for part in cd.split(';').skip(1) {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("filename*=") {
            let raw_val = &trimmed[trimmed.len() - rest.len()..];
            let value = raw_val.split("''").nth(1).unwrap_or(raw_val).trim_matches('"');
            let decoded = url::form_urlencoded::parse(format!("k={value}").as_bytes())
                .next()
                .map(|(_, v)| v.into_owned())
                .unwrap_or_else(|| value.to_string());
            if !decoded.is_empty() {
                return Some(decoded);
            }
        }
    }
    for part in cd.split(';').skip(1) {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("filename=") {
            let raw_val = &trimmed[trimmed.len() - rest.len()..];
            let cleaned = raw_val.trim().trim_matches('"');
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '\\' | '/' | ';'))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        String::new()
    } else {
        trimmed.to_string()
    }
}

fn is_rfc5987_attr_char(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
        )
}

fn encode_rfc5987(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if is_rfc5987_attr_char(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn format_content_disposition(filename: &str) -> String {
    let clean = sanitize_filename(filename);
    let clean = if clean.is_empty() {
        "download".to_string()
    } else {
        clean
    };

    let ascii_only: String = clean
        .chars()
        .filter(|c| c.is_ascii() && !c.is_ascii_control() && !matches!(c, '"' | '\\' | '/' | ';'))
        .collect();
    let ascii_trimmed = ascii_only.trim();
    let ascii_fallback = if ascii_trimmed.is_empty() || ascii_trimmed == "." || ascii_trimmed == ".." {
        "download".to_string()
    } else if ascii_trimmed.starts_with('.') {
        format!("download{ascii_trimmed}")
    } else {
        ascii_trimmed.to_string()
    };

    if clean == ascii_fallback {
        format!("attachment; filename=\"{ascii_fallback}\"")
    } else {
        let encoded = encode_rfc5987(&clean);
        format!("attachment; filename=\"{ascii_fallback}\"; filename*=UTF-8''{encoded}")
    }
}

pub fn format_upstream_error(status: u16) -> String {
    let reason = match status {
        400 => "Bad Request",
        401 => "Authentication required by the file server",
        403 => "The file server refused access (hotlink protection or expired link)",
        404 => "File not found on the remote server",
        405 => "Method not allowed by the remote server",
        410 => "This download link has expired or been removed",
        416 => "Requested byte range is not satisfiable",
        429 => "The file server is rate-limiting requests",
        500 => "The remote file server encountered an internal error",
        502 | 503 | 504 => "The remote file server is temporarily unavailable",
        _ => "Upstream server returned an error",
    };
    format!("Upstream error ({status}): {reason}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_proxy_paths() {
        assert_eq!(
            parse_target_url("/proxy/", ""),
            Err(ProxyError::BadRequest("Error: No URL provided."))
        );
        assert_eq!(
            parse_target_url("/proxy", ""),
            Err(ProxyError::BadRequest("Error: No URL provided."))
        );
        assert_eq!(
            parse_target_url("/proxy/", "?url="),
            Err(ProxyError::BadRequest("Error: No URL provided."))
        );
        assert_eq!(
            parse_target_url("/proxy/https://", ""),
            Err(ProxyError::BadRequest(
                "Error: Invalid or improperly formatted URL."
            ))
        );
    }

    #[test]
    fn parses_query_url_preserving_http_and_nested_query() {
        let parsed = parse_target_url(
            "/proxy",
            "?url=http%3A%2F%2Fmirror.example.org%3A8080%2Ffile.iso%3Fsig%3Dabc%26v%3D1&token=secret",
        )
        .unwrap();
        assert_eq!(
            parsed.as_str(),
            "http://mirror.example.org:8080/file.iso?sig=abc&v=1"
        );
    }

    #[test]
    fn parses_legacy_path_with_collapsed_slashes_and_http() {
        let parsed = parse_target_url("/proxy/http:/example.com/archive.zip", "?dl=1&token=s").unwrap();
        assert_eq!(parsed.as_str(), "http://example.com/archive.zip?dl=1");

        let bare = parse_target_url("/proxy/cdn.example.com/app.tar.gz", "").unwrap();
        assert_eq!(bare.as_str(), "https://cdn.example.com/app.tar.gz");
    }

    #[test]
    fn rejects_non_http_schemes_and_credentials() {
        assert!(parse_target_url("/proxy", "?url=file:///etc/passwd").is_err());
        assert!(parse_target_url("/proxy", "?url=javascript:alert(1)").is_err());
        assert!(parse_target_url("/proxy/ftp://example.com/a.zip", "").is_err());
        assert!(parse_target_url("/proxy", "?url=https://user:pass@example.com/a.zip").is_err());
        let with_port = parse_target_url("/proxy/cdn.example.com:8080/a.zip", "").unwrap();
        assert_eq!(with_port.as_str(), "https://cdn.example.com:8080/a.zip");
    }

    #[test]
    fn blocks_ssrf_targets_and_enforces_host_lists() {
        let localhost = Url::parse("http://localhost:8080/secret").unwrap();
        assert!(validate_target_host(&localhost, &[], &[]).is_err());

        let metadata = Url::parse("http://169.254.169.254/latest/meta-data").unwrap();
        assert!(validate_target_host(&metadata, &[], &[]).is_err());

        let ipv6_loop = Url::parse("http://[::1]/admin").unwrap();
        assert!(validate_target_host(&ipv6_loop, &[], &[]).is_err());

        let ipv6_mapped = Url::parse("http://[::ffff:127.0.0.1]/admin").unwrap();
        assert!(validate_target_host(&ipv6_mapped, &[], &[]).is_err());

        let public = Url::parse("https://releases.ubuntu.com/24.04/ubuntu.iso").unwrap();
        assert!(validate_target_host(&public, &[], &[]).is_ok());
        assert!(validate_target_host(&public, &["ubuntu.com".into()], &[]).is_ok());
        assert!(validate_target_host(&public, &["debian.org".into()], &[]).is_err());
        assert!(validate_target_host(&public, &[], &["releases.ubuntu.com".into()]).is_err());
    }

    #[test]
    fn derives_safe_filenames() {
        let u = Url::parse("https://example.com/files/my%20app.zip?dl=1").unwrap();
        assert_eq!(derive_filename(&u, None), "my app.zip");
        assert_eq!(
            derive_filename(&u, Some("attachment; filename=\"evil\\x.exe\"")),
            "evilx.exe"
        );
        assert_eq!(
            derive_filename(&u, Some("attachment; filename=\"evil;x.exe\"")),
            "evil"
        );
        assert_eq!(
            derive_filename(&u, Some("attachment; filename*=UTF-8''release%20v2.tar.gz")),
            "release v2.tar.gz"
        );
    }

    #[test]
    fn formats_content_disposition_for_ascii_and_unicode() {
        assert_eq!(
            format_content_disposition("archive.zip"),
            "attachment; filename=\"archive.zip\""
        );
        let bangla = format_content_disposition("বাং.zip");
        assert!(bangla.is_ascii());
        assert_eq!(
            bangla,
            "attachment; filename=\"download.zip\"; filename*=UTF-8''%E0%A6%AC%E0%A6%BE%E0%A6%82.zip"
        );
        let mixed = format_content_disposition("report বাংলা.pdf");
        assert!(mixed.is_ascii());
        assert!(mixed.starts_with("attachment; filename=\"report .pdf\"; filename*=UTF-8''")
            || mixed.starts_with("attachment; filename=\"report .pdf\"")
            || mixed.contains("filename*=UTF-8''"));
    }

    #[test]
    fn constant_time_eq_works() {
        assert!(constant_time_eq(b"secret123", b"secret123"));
        assert!(!constant_time_eq(b"secret123", b"secret124"));
        assert!(!constant_time_eq(b"secret123", b"secret12"));
    }
}
