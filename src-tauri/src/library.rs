//! Fetching a printer or resin profile from the web, only when the user asks for it (the `library add URL` command
//! and the import field of the library section). The text goes back to the frontend, which reads the formats.

const MAX_BYTES: usize = 1_000_000;

/// Checks that `url` may be fetched: https only, with a host.
pub fn check_url(url: &str) -> Result<reqwest::Url, String> {
    let u = reqwest::Url::parse(url.trim()).map_err(|e| format!("not a valid URL: {e}"))?;
    if u.scheme() != "https" {
        return Err("only https URLs can be imported".into());
    }
    if u.host_str().is_none() {
        return Err("the URL has no host".into());
    }
    Ok(u)
}

/// The text of a settings file on the web (at most 1 MB).
pub async fn fetch_text(url: &str) -> Result<String, String> {
    let u = check_url(url)?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent("frederic-coultier")
        .build()
        .map_err(|e| e.to_string())?;
    let mut res = client.get(u).send().await.map_err(|e| format!("cannot fetch {url}: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("{url} answered {}", res.status().as_u16()));
    }
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_BYTES {
            return Err("that file is too big for a settings file".into());
        }
    }
    String::from_utf8(body).map_err(|_| "the file is not text".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_urls_pass() {
        assert!(check_url("https://example.com/a.toml").is_ok());
        assert!(check_url("http://example.com/a.toml").unwrap_err().contains("https"));
        assert!(check_url("file:///etc/passwd").is_err());
        assert!(check_url("nonsense").is_err());
    }
}
