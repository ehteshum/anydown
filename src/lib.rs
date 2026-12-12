mod proxy;

use proxy::{
    constant_time_eq, derive_filename, extract_query_param, format_content_disposition,
    format_upstream_error, is_allowed_method, parse_host_list, parse_target_url,
    validate_target_host, ProxyError, ALLOWED_REQUEST_HEADERS, PROXY_USER_AGENT,
};
use worker::*;

fn error_response(err: ProxyError) -> Result<Response> {
    let headers = Headers::new();
    headers.set("Content-Type", "text/plain; charset=utf-8")?;
    headers.set("X-Content-Type-Options", "nosniff")?;
    headers.set("Access-Control-Allow-Origin", "*")?;
    Ok(Response::ok(err.message())?
        .with_status(err.status_code())
        .with_headers(headers))
}

fn cors_preflight_response() -> Result<Response> {
    let headers = Headers::new();
    headers.set("Access-Control-Allow-Origin", "*")?;
    headers.set("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS")?;
    headers.set(
        "Access-Control-Allow-Headers",
        "Range, If-Range, If-Modified-Since, If-None-Match, Authorization",
    )?;
    headers.set("Access-Control-Max-Age", "86400")?;
    Ok(Response::empty()?.with_status(204).with_headers(headers))
}

fn check_auth(req: &Request, env: &Env, raw_query: &str) -> std::result::Result<(), ProxyError> {
    let expected = match env.secret("AUTH_TOKEN").or_else(|_| env.var("AUTH_TOKEN")) {
        Ok(v) => v.to_string(),
        Err(_) => return Ok(()),
    };
    let expected = expected.trim();
    if expected.is_empty() {
        return Ok(());
    }

    if let Ok(Some(auth_header)) = req.headers().get("authorization") {
        if let Some(bearer) = auth_header.strip_prefix("Bearer ") {
            if constant_time_eq(bearer.trim().as_bytes(), expected.as_bytes()) {
                return Ok(());
            }
        }
    }

    if let Some(token) = extract_query_param(raw_query, "token") {
        if constant_time_eq(token.as_bytes(), expected.as_bytes()) {
            return Ok(());
        }
    }

    Err(ProxyError::Unauthorized(
        "Error: Valid AUTH_TOKEN required.",
    ))
}

fn env_var_opt(env: &Env, name: &str) -> Option<String> {
    env.var(name).ok().map(|v| v.to_string())
}

async fn handle_proxy(req: Request, env: &Env) -> Result<Response> {
    let method_str = req.method().to_string();
    if method_str == "OPTIONS" {
        return cors_preflight_response();
    }
    if !is_allowed_method(&method_str) {
        return error_response(ProxyError::MethodNotAllowed(
            "Error: Only GET and HEAD methods are supported.",
        ));
    }

    let req_url = req.url()?;
    let raw_query = req_url.query().unwrap_or("");

    if let Err(err) = check_auth(&req, env, raw_query) {
        return error_response(err);
    }

    let target_url = match parse_target_url(req_url.path(), raw_query) {
        Ok(u) => u,
        Err(err) => return error_response(err),
    };

    let allowed_hosts = parse_host_list(env_var_opt(env, "ALLOWED_HOSTS").as_deref());
    let blocked_hosts = parse_host_list(env_var_opt(env, "BLOCKED_HOSTS").as_deref());

    if let Err(err) = validate_target_host(&target_url, &allowed_hosts, &blocked_hosts) {
        return error_response(err);
    }

    let mut current_url = target_url;
    const MAX_REDIRECTS: usize = 5;

    let upstream_resp = {
        let mut hops = 0usize;
        loop {
            let upstream_headers = Headers::new();
            for header_name in ALLOWED_REQUEST_HEADERS {
                if let Ok(Some(val)) = req.headers().get(header_name) {
                    upstream_headers.set(header_name, &val)?;
                }
            }
            let ua = req
                .headers()
                .get("user-agent")
                .ok()
                .flatten()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| PROXY_USER_AGENT.to_string());
            upstream_headers.set("User-Agent", &ua)?;

            let mut init = RequestInit::new();
            init.with_method(req.method())
                .with_headers(upstream_headers)
                .with_redirect(RequestRedirect::Manual);

            let upstream_req = Request::new_with_init(current_url.as_str(), &init)?;
            let resp = match Fetch::Request(upstream_req).send().await {
                Ok(r) => r,
                Err(e) => {
                    console_error!("Upstream fetch error for {}: {:?}", current_url, e);
                    return Response::error("Error: Failed to fetch upstream resource.", 502);
                }
            };

            let status = resp.status_code();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if let Ok(Some(location)) = resp.headers().get("location") {
                    if hops >= MAX_REDIRECTS {
                        return Response::error("Error: Too many upstream redirects.", 502);
                    }
                    let next_url = match current_url.join(&location) {
                        Ok(u) if matches!(u.scheme(), "http" | "https") => u,
                        _ => {
                            return error_response(ProxyError::BadRequest(
                                "Error: Invalid redirect target from upstream.",
                            ));
                        }
                    };
                    if let Err(err) = validate_target_host(&next_url, &allowed_hosts, &blocked_hosts) {
                        return error_response(err);
                    }
                    current_url = next_url;
                    hops += 1;
                    continue;
                }
            }

            break resp;
        }
    };

    let status = upstream_resp.status_code();

    if status >= 400 {
        let headers = Headers::new();
        headers.set("Content-Type", "text/plain; charset=utf-8")?;
        headers.set("X-Content-Type-Options", "nosniff")?;
        headers.set("Access-Control-Allow-Origin", "*")?;
        headers.set("Access-Control-Expose-Headers", "Content-Type")?;
        let safe_status = status.clamp(400, 599);
        if method_str == "HEAD" {
            return Ok(Response::empty()?
                .with_status(safe_status)
                .with_headers(headers));
        }
        return Ok(Response::ok(format_upstream_error(status))?
            .with_status(safe_status)
            .with_headers(headers));
    }

    let upstream_cd = upstream_resp
        .headers()
        .get("content-disposition")
        .ok()
        .flatten();
    let filename = derive_filename(&current_url, upstream_cd.as_deref());

    let new_headers = Headers::new();
    for (k, v) in upstream_resp.headers().entries() {
        let lower = k.to_ascii_lowercase();
        if lower == "set-cookie" || lower == "content-security-policy" {
            continue;
        }
        let _ = new_headers.append(&k, &v);
    }

    new_headers.set("X-Content-Type-Options", "nosniff")?;
    if matches!(status, 200 | 206) {
        new_headers.set(
            "Content-Disposition",
            &format_content_disposition(&filename),
        )?;
    }
    new_headers.set("Access-Control-Allow-Origin", "*")?;
    new_headers.set(
        "Access-Control-Expose-Headers",
        "Content-Length, Content-Range, Accept-Ranges, Content-Disposition, Content-Type",
    )?;

    Ok(upstream_resp.with_headers(new_headers))
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    console_error_panic_hook::set_once();

    let url = req.url()?;
    let path = url.path();

    if path == "/proxy" || path.starts_with("/proxy/") {
        return handle_proxy(req, &env).await;
    }

    let assets = env.assets("ANYFLARE_ASSETS")?;
    assets.fetch_request(req).await
}
