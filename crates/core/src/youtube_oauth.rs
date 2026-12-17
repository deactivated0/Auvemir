//! Read-only YouTube Data API access using Google's desktop OAuth flow.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    client_id: String,
    client_secret: String,
    refresh_token: String,
}

fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}
fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}
fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .build()?)
}

fn callback_code(target: &str, state: &str) -> Result<Option<String>> {
    ensure!(
        target.starts_with("/oauth2/callback?"),
        "Invalid callback path"
    );
    let url = Url::parse(&format!("http://127.0.0.1{target}"))?;
    let pairs: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    ensure!(
        pairs.get("state").is_some_and(|s| s == state),
        "Invalid OAuth state"
    );
    if pairs.contains_key("error") {
        bail!("Google authorization was declined");
    }
    Ok(pairs
        .get("code")
        .filter(|s| !s.is_empty() && s.len() < 4096)
        .cloned())
}

pub async fn authorize(
    client_id: String,
    client_secret: String,
    open: impl FnOnce(&str) -> Result<()> + Send,
) -> Result<Credentials> {
    ensure!(
        client_id.ends_with(".apps.googleusercontent.com")
            && client_id.len() <= 256
            && !client_id.chars().any(char::is_whitespace),
        "Enter a Google desktop OAuth client ID"
    );
    ensure!(
        !client_secret.is_empty() && client_secret.len() <= 512,
        "Enter the OAuth client secret"
    );
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let redirect = format!("http://{}/oauth2/callback", listener.local_addr()?);
    let state = random_token();
    let verifier = random_token();
    let mut url = Url::parse("https://accounts.google.com/o/oauth2/v2/auth")?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", client_id.as_str()),
        ("redirect_uri", redirect.as_str()),
        ("response_type", "code"),
        ("scope", "https://www.googleapis.com/auth/youtube.readonly"),
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("state", state.as_str()),
        ("code_challenge", &challenge(&verifier)),
        ("code_challenge_method", "S256"),
    ]);
    open(url.as_str())?;
    let code = tokio::time::timeout(Duration::from_secs(180), async {
        loop {
            let (mut stream, _) = listener.accept().await?;
            let mut request = Vec::new();
            let read = tokio::time::timeout(Duration::from_secs(3), async {
                let mut buf = [0u8; 1024];
                while request.len() < 8192 && !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut buf).await?;
                    if n == 0 { break; }
                    request.extend_from_slice(&buf[..n]);
                }
                Ok::<_, std::io::Error>(())
            }).await;
            let target = if read.is_ok_and(|r| r.is_ok()) {
                std::str::from_utf8(&request).ok().and_then(|r| r.lines().next())
                    .and_then(|line| line.strip_prefix("GET ")).and_then(|line| line.split_once(' ').map(|p| p.0))
            } else { None };
            let parsed = target.map(|target| callback_code(target, &state));
            let valid = matches!(&parsed, Some(Ok(Some(_))));
            let body = if valid { "Authorization received. You can close this window." } else { "Invalid or canceled authorization." };
            let response = format!("HTTP/1.1 {}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}", if valid { "200 OK" } else { "400 Bad Request" }, body.len(), body);
            let _ = stream.write_all(response.as_bytes()).await;
            if let Some(Ok(Some(code))) = parsed { break Ok::<_, anyhow::Error>(code); }
            if let Some(Err(error)) = parsed && error.to_string() == "Google authorization was declined" { return Err(error); }
        }
    }).await.context("Google authorization timed out")??;
    let response = client()?
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("grant_type", "authorization_code"),
        ])
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("Google token exchange failed"))?;
    ensure!(
        response.status().is_success(),
        "Google token exchange returned HTTP {}",
        response.status()
    );
    let token: serde_json::Value = crate::network::json_limited(response, 64 * 1024).await?;
    let refresh_token = token["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Google did not return a refresh token")?
        .to_owned();
    Ok(Credentials {
        client_id,
        client_secret,
        refresh_token,
    })
}

async fn access(credentials: &Credentials) -> Result<String> {
    let response = client()?
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", credentials.client_id.as_str()),
            ("client_secret", credentials.client_secret.as_str()),
            ("refresh_token", credentials.refresh_token.as_str()),
            ("grant_type", "refresh_token"),
        ])
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("Google token refresh failed"))?;
    ensure!(
        response.status().is_success(),
        "Google authorization expired or was denied. Connect again."
    );
    let token: serde_json::Value = crate::network::json_limited(response, 64 * 1024).await?;
    Ok(token["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Missing access token")?
        .into())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

async fn list(
    credentials: &Credentials,
    endpoint: &str,
    params: &[(&str, &str)],
    limit: usize,
) -> Result<Vec<serde_json::Value>> {
    let token = access(credentials).await?;
    let client = client()?;
    let mut next = None;
    let mut rows = Vec::new();
    for _ in 0..10 {
        let mut request = client
            .get(format!(
                "https://youtube.googleapis.com/youtube/v3/{endpoint}"
            ))
            .bearer_auth(&token)
            .query(params)
            .query(&[("maxResults", "50")]);
        if let Some(page) = &next {
            request = request.query(&[("pageToken", page)]);
        }
        let response = request
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("YouTube API request failed"))?;
        ensure!(
            response.status().is_success(),
            "YouTube API returned HTTP {}",
            response.status()
        );
        let data: serde_json::Value =
            crate::network::json_limited(response, 4 * 1024 * 1024).await?;
        rows.extend(
            data["items"]
                .as_array()
                .into_iter()
                .flatten()
                .take(limit.saturating_sub(rows.len()))
                .cloned(),
        );
        next = data["nextPageToken"]
            .as_str()
            .filter(|s| s.len() <= 1024)
            .map(str::to_owned);
        if next.is_none() || rows.len() >= limit {
            break;
        }
    }
    Ok(rows)
}

pub async fn playlists(credentials: &Credentials) -> Result<Vec<(String, String)>> {
    Ok(list(
        credentials,
        "playlists",
        &[("part", "snippet"), ("mine", "true")],
        500,
    )
    .await?
    .into_iter()
    .filter_map(|row| {
        let id = row["id"].as_str()?;
        valid_id(id).then(|| {
            (
                id.to_owned(),
                row["snippet"]["title"]
                    .as_str()
                    .unwrap_or("Playlist")
                    .to_owned(),
            )
        })
    })
    .collect())
}

pub async fn playlist_items(
    credentials: &Credentials,
    id: &str,
    server: &str,
) -> Result<Vec<crate::model::Media>> {
    ensure!(
        valid_id(id) && valid_id(server),
        "Invalid playlist identity"
    );
    Ok(list(
        credentials,
        "playlistItems",
        &[("part", "snippet,contentDetails"), ("playlistId", id)],
        500,
    )
    .await?
    .into_iter()
    .filter_map(|row| {
        let video = row["contentDetails"]["videoId"].as_str()?;
        if video.len() != 11 || !valid_id(video) {
            return None;
        }
        let snippet = &row["snippet"];
        let title = snippet["title"].as_str().unwrap_or("YouTube video");
        if matches!(title, "Private video" | "Deleted video") {
            return None;
        }
        let mut media = crate::model::Media::new(
            crate::model::MediaKind::OnlineMusic,
            &format!("server:{server}"),
            &format!("auvemir://server/{server}/{video}"),
            title,
        );
        media.artist = snippet["videoOwnerChannelTitle"]
            .as_str()
            .unwrap_or("")
            .into();
        Some(media)
    })
    .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_state_and_callback_path() {
        assert_eq!(
            callback_code("/oauth2/callback?state=s&code=abc", "s")
                .unwrap()
                .as_deref(),
            Some("abc")
        );
        assert!(callback_code("/oauth2/callback?state=bad&code=abc", "s").is_err());
        assert!(callback_code("/other?state=s&code=abc", "s").is_err());
        assert!(callback_code("/oauth2/callback?state=s&error=access_denied", "s").is_err());
    }
    #[test]
    fn pkce_is_url_safe_and_random() {
        let a = random_token();
        assert_eq!(a.len(), 43);
        assert_eq!(challenge(&a).len(), 43);
        assert_ne!(a, random_token());
    }
}
