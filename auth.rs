//! Microsoft-Login per Device-Code-Flow:
//! Microsoft -> Xbox Live -> XSTS -> Minecraft-Token -> Profil.

use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tauri_plugin_opener::OpenerExt;

use crate::{state::AppState, util};

const DEVICE_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const SCOPE: &str = "XboxLive.signin offline_access";

#[derive(Serialize, Deserialize, Clone)]
pub struct Account {
    pub username: String,
    pub uuid: String,
    pub mc_token: String,
    pub mc_expires_at: u64,
    pub refresh_token: String,
}

#[derive(Serialize, Clone)]
pub struct PublicAccount {
    pub username: String,
    pub uuid: String,
}

impl From<&Account> for PublicAccount {
    fn from(a: &Account) -> Self {
        Self {
            username: a.username.clone(),
            uuid: a.uuid.clone(),
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn file(st: &AppState) -> PathBuf {
    st.root.join("account.json")
}

pub fn load(st: &AppState) -> Option<Account> {
    util::read_json(&file(st))
}

fn save(st: &AppState, acc: &Account) -> Result<()> {
    util::write_json(&file(st), acc)
}

pub fn logout(st: &AppState) {
    let _ = std::fs::remove_file(file(st));
}

async fn post_form(
    st: &AppState,
    url: &str,
    form: &[(&str, &str)],
) -> Result<(reqwest::StatusCode, Value)> {
    let r = st.http.post(url).form(form).send().await?;
    let status = r.status();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    Ok((status, v))
}

fn xsts_error(code: Option<u64>) -> String {
    match code {
        Some(2148916233) => "Dieses Microsoft-Konto hat kein Xbox-Profil. Erstelle eines auf xbox.com und versuche es erneut.".into(),
        Some(2148916235) => "Xbox Live ist in deinem Land nicht verfügbar.".into(),
        Some(2148916236) | Some(2148916237) => "Das Konto braucht eine Altersverifikation bei Xbox.".into(),
        Some(2148916238) => "Kinderkonto: Ein Erwachsener muss das Konto zu einer Microsoft-Familie hinzufügen.".into(),
        Some(c) => format!("Xbox-Fehler {c}"),
        None => "Xbox-Anmeldung fehlgeschlagen.".into(),
    }
}

/// Microsoft-Token -> Minecraft-Token (+ Gültigkeit in Sekunden)
async fn minecraft_token(st: &AppState, ms_access: &str) -> Result<(String, u64)> {
    // 1. Xbox Live
    let xbl: Value = st
        .http
        .post("https://user.auth.xboxlive.com/user/authenticate")
        .header("Accept", "application/json")
        .json(&json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": format!("d={ms_access}")
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        }))
        .send()
        .await?
        .error_for_status()
        .context("Xbox-Live-Anmeldung fehlgeschlagen")?
        .json()
        .await?;
    let xbl_token = xbl["Token"]
        .as_str()
        .ok_or_else(|| anyhow!("Xbox-Antwort ohne Token"))?;
    let uhs = xbl["DisplayClaims"]["xui"][0]["uhs"]
        .as_str()
        .ok_or_else(|| anyhow!("Xbox-Antwort ohne uhs"))?;

    // 2. XSTS
    let r = st
        .http
        .post("https://xsts.auth.xboxlive.com/xsts/authorize")
        .header("Accept", "application/json")
        .json(&json!({
            "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl_token] },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT"
        }))
        .send()
        .await?;
    if !r.status().is_success() {
        let v: Value = r.json().await.unwrap_or(Value::Null);
        bail!(xsts_error(v["XErr"].as_u64()));
    }
    let xsts: Value = r.json().await?;
    let xsts_token = xsts["Token"]
        .as_str()
        .ok_or_else(|| anyhow!("XSTS-Antwort ohne Token"))?;

    // 3. Minecraft
    let r = st
        .http
        .post("https://api.minecraftservices.com/authentication/login_with_xbox")
        .json(&json!({ "identityToken": format!("XBL3.0 x={uhs};{xsts_token}") }))
        .send()
        .await?;
    if !r.status().is_success() {
        let status = r.status();
        let body = r.text().await.unwrap_or_default();
        bail!(
            "Minecraft-Anmeldung abgelehnt ({status}). Falls das bei jedem Login passiert, muss deine Azure-App noch von Mojang freigegeben werden (siehe README). Antwort: {body}"
        );
    }
    let mc: Value = r.json().await?;
    let token = mc["access_token"]
        .as_str()
        .ok_or_else(|| anyhow!("Minecraft-Antwort ohne access_token"))?
        .to_string();
    Ok((token, mc["expires_in"].as_u64().unwrap_or(86400)))
}

async fn profile(st: &AppState, mc_token: &str) -> Result<(String, String)> {
    let r = st
        .http
        .get("https://api.minecraftservices.com/minecraft/profile")
        .bearer_auth(mc_token)
        .send()
        .await?;
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        bail!("Dieses Konto besitzt Minecraft: Java Edition nicht.");
    }
    let v: Value = r.error_for_status()?.json().await?;
    let name = v["name"]
        .as_str()
        .ok_or_else(|| anyhow!("Profil ohne Namen"))?
        .to_string();
    let id = v["id"]
        .as_str()
        .ok_or_else(|| anyhow!("Profil ohne ID"))?
        .to_string();
    Ok((name, id))
}

async fn build_account(st: &AppState, ms_access: &str, refresh: String) -> Result<Account> {
    let (mc_token, expires_in) = minecraft_token(st, ms_access).await?;
    let (username, uuid) = profile(st, &mc_token).await?;
    Ok(Account {
        username,
        uuid,
        mc_token,
        mc_expires_at: now() + expires_in,
        refresh_token: refresh,
    })
}

/// Startet den Login. Die Oberfläche bekommt das Event "login_code" und zeigt den Code an,
/// der Browser wird automatisch geöffnet.
pub async fn login(app: &AppHandle, st: &AppState) -> Result<PublicAccount> {
    let cid = st.cfg.client_id.as_str();
    let (status, dc) = post_form(st, DEVICE_URL, &[("client_id", cid), ("scope", SCOPE)]).await?;
    if !status.is_success() {
        bail!(
            "Anmeldung konnte nicht gestartet werden: {}",
            dc["error_description"]
                .as_str()
                .unwrap_or("unbekannter Fehler (client_id in launcher.json prüfen)")
        );
    }
    let user_code = dc["user_code"]
        .as_str()
        .ok_or_else(|| anyhow!("Antwort ohne user_code"))?
        .to_string();
    let device_code = dc["device_code"]
        .as_str()
        .ok_or_else(|| anyhow!("Antwort ohne device_code"))?
        .to_string();
    let uri = dc["verification_uri"]
        .as_str()
        .unwrap_or("https://www.microsoft.com/link")
        .to_string();
    let mut interval = dc["interval"].as_u64().unwrap_or(5);
    let deadline = now() + dc["expires_in"].as_u64().unwrap_or(900);

    let _ = app.emit("login_code", json!({ "code": user_code, "url": uri }));
    let _ = app.opener().open_url(uri.clone(), None::<&str>);

    let (ms_access, refresh) = loop {
        tokio::time::sleep(Duration::from_secs(interval)).await;
        if now() > deadline {
            bail!("Der Anmelde-Code ist abgelaufen. Bitte erneut versuchen.");
        }
        let (status, t) = post_form(
            st,
            TOKEN_URL,
            &[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", cid),
                ("device_code", device_code.as_str()),
            ],
        )
        .await?;
        if status.is_success() {
            let a = t["access_token"]
                .as_str()
                .ok_or_else(|| anyhow!("Antwort ohne access_token"))?;
            let r = t["refresh_token"]
                .as_str()
                .ok_or_else(|| anyhow!("Antwort ohne refresh_token"))?;
            break (a.to_string(), r.to_string());
        }
        match t["error"].as_str() {
            Some("authorization_pending") => continue,
            Some("slow_down") => {
                interval += 5;
                continue;
            }
            Some("authorization_declined") => bail!("Die Anmeldung wurde abgelehnt."),
            Some("expired_token") => {
                bail!("Der Anmelde-Code ist abgelaufen. Bitte erneut versuchen.")
            }
            _ => bail!(
                "Anmeldung fehlgeschlagen: {}",
                t["error_description"]
                    .as_str()
                    .unwrap_or("unbekannter Fehler")
            ),
        }
    };

    let acc = build_account(st, &ms_access, refresh).await?;
    save(st, &acc)?;
    Ok(PublicAccount::from(&acc))
}

/// Liefert ein gültiges Konto und erneuert die Sitzung bei Bedarf.
pub async fn ensure(st: &AppState) -> Result<Account> {
    let acc = load(st).ok_or_else(|| anyhow!("Du bist nicht angemeldet."))?;
    if acc.mc_expires_at > now() + 120 {
        return Ok(acc);
    }
    let (status, t) = post_form(
        st,
        TOKEN_URL,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", st.cfg.client_id.as_str()),
            ("refresh_token", acc.refresh_token.as_str()),
            ("scope", SCOPE),
        ],
    )
    .await?;
    if !status.is_success() {
        bail!("Deine Sitzung ist abgelaufen. Bitte melde dich neu an.");
    }
    let access = t["access_token"]
        .as_str()
        .ok_or_else(|| anyhow!("Antwort ohne access_token"))?;
    let refresh = t["refresh_token"]
        .as_str()
        .unwrap_or(acc.refresh_token.as_str())
        .to_string();
    let fresh = build_account(st, access, refresh).await?;
    save(st, &fresh)?;
    Ok(fresh)
}
