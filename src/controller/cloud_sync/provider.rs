use crate::playback::mixer_routing::Session;
use reqwest::blocking::{Client, RequestBuilder};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{io::Read, time::Duration};
use zeroize::{Zeroize, Zeroizing};

#[derive(Serialize)]
pub(super) struct Change {
    pub base_revision: i64,
    pub item: String,
    pub changed_ms: i64,
    pub seed: bool,
    pub payload: String,
}

#[derive(Deserialize)]
pub(super) struct Document {
    pub item: String,
    pub changed_ms: i64,
    pub revision: i64,
    pub device: String,
    pub payload: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Tokens {
    access_token: String,
    refresh_token: String,
}
impl Drop for Tokens {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
    }
}
#[derive(Deserialize)]
pub(super) struct Remote {
    pub account: String,
    pub device: String,
    pub changed_ms: i64,
    pub payload: Session,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NetworkIssue {
    Offline,
    Temporary,
}

pub(super) struct Provider {
    pub origin: String,
    key: String,
    client: Client,
    // The blocking provider belongs exclusively to the cloud worker.
    issue: std::cell::Cell<Option<NetworkIssue>>,
}
impl Provider {
    pub fn configured() -> bool {
        std::env::var_os("DRDJ_SUPABASE_URL").is_some()
            && std::env::var_os("DRDJ_SUPABASE_PUBLISHABLE_KEY").is_some()
    }
    pub fn new() -> Result<Self, String> {
        let url = url::Url::parse(
            &std::env::var("DRDJ_SUPABASE_URL")
                .map_err(|_| "Supabase project is not configured")?,
        )
        .map_err(|_| "Invalid Supabase project URL")?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err("Supply the HTTPS origin of the Supabase project".into());
        }
        let key = std::env::var("DRDJ_SUPABASE_PUBLISHABLE_KEY")
            .map_err(|_| "Missing Supabase publishable key")?;
        if !key.starts_with("sb_publishable_") || key.len() > 512 {
            return Err("A Supabase publishable key is required".into());
        }
        let client = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|_| "Cannot create HTTPS client")?;
        Ok(Self {
            origin: url.origin().ascii_serialization(),
            key,
            client,
            issue: std::cell::Cell::new(None),
        })
    }
    pub fn take_issue(&self) -> Option<NetworkIssue> {
        self.issue.take()
    }
    fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }
    fn call<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, String> {
        self.bounded(request, 65536)
    }
    fn bounded<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        limit: u64,
    ) -> Result<T, String> {
        self.issue.set(None);
        let response = request
            .header("apikey", &self.key)
            .send()
            .map_err(|error| {
                if error.is_connect() {
                    self.issue.set(Some(NetworkIssue::Offline));
                    "Cannot connect to Supabase. Check your internet connection."
                } else {
                    self.issue.set(Some(NetworkIssue::Temporary));
                    "Cloud request interrupted. Local changes are retained."
                }
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(match status.as_u16() {
                401 => "HTTP 401. Sign in again to continue syncing.".into(),
                403 => "Cloud access denied. Check the account and project permissions.".into(),
                413 => "Upload too large. Reduce the selected content and try again.".into(),
                408 | 429 | 500..=599 => {
                    self.issue.set(Some(NetworkIssue::Temporary));
                    format!(
                        "Cloud temporarily unavailable (HTTP {}). Local changes are retained.",
                        status.as_u16()
                    )
                }
                code => format!("Cloud request failed (HTTP {code}). Local changes are retained."),
            });
        }
        let mut bytes = Zeroizing::new(Vec::new());
        response
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| {
                self.issue.set(Some(NetworkIssue::Temporary));
                "Cloud response interrupted. Local changes are retained."
            })?;
        if bytes.len() as u64 > limit {
            return Err("Supabase response exceeded the size limit".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "Unexpected Supabase response".into())
    }
    pub fn documents(
        &self,
        tokens: &Tokens,
        user: &str,
        device: &str,
        category: &str,
        after: i64,
        changes: &[Change],
    ) -> Result<Vec<Document>, String> {
        #[derive(Deserialize)]
        struct Page {
            account: String,
            category: String,
            documents: Vec<Document>,
        }
        let request = self
            .client
            .post(self.endpoint("/rest/v1/rpc/drdj_sync_documents"))
            .bearer_auth(&tokens.access_token)
            .json(&serde_json::json!({"p_device":device,"p_category":category,
                "p_after":after,"p_changes":changes}));
        let page: Page = self.bounded(request, 8 * 1024 * 1024)?;
        if page.account != user
            || page.category != category
            || page.documents.len() > 32
            || (!changes.is_empty() && page.documents.len() != changes.len())
        {
            return Err("Missing or unrelated cloud documents".into());
        }
        let mut cursor = after;
        for (i, doc) in page.documents.iter().enumerate() {
            if !uuid(&doc.device)
                || doc.revision <= 0
                || doc.changed_ms <= 0
                || doc.changed_ms > chrono::Utc::now().timestamp_millis() + 300_000
                || doc.payload.len() > 196_608
                || doc.item.len() != 64
                || !doc
                    .item
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return Err("Invalid cloud document".into());
            }
            if let Some(sent) = changes.get(i) {
                let version = (doc.changed_ms, doc.device.as_str());
                let local = (sent.changed_ms, device);
                let deletion_wins = matches!(category, "playlists" | "library")
                    && doc.payload == "null"
                    && sent.payload != "null";
                if doc.item != sent.item
                    || (!sent.seed && version < local && !deletion_wins)
                    || (version == local && doc.payload != sent.payload)
                {
                    return Err("Unexpected server acknowledgement. Changes retained.".into());
                }
            } else if doc.revision <= cursor {
                return Err("Invalid cloud revision order".into());
            }
            cursor = doc.revision;
        }
        Ok(page.documents)
    }
    pub fn send_code(&self, email: &str) -> Result<(), String> {
        if email.is_empty() || email.len() > 254 || !email.contains('@') {
            return Err("Enter a valid email address".into());
        }
        self.call::<serde_json::Value>(
            self.client
                .post(self.endpoint("/auth/v1/otp"))
                .json(&serde_json::json!({"email":email,"create_user":false})),
        )
        .map(|_| ())
    }
    pub fn confirm(&self, email: &str, code: &str) -> Result<Tokens, String> {
        if email.is_empty()
            || email.len() > 254
            || !(6..=12).contains(&code.len())
            || !code.bytes().all(|v| v.is_ascii_digit())
        {
            return Err("Enter the emailed confirmation code".into());
        }
        self.call(
            self.client
                .post(self.endpoint("/auth/v1/verify"))
                .json(&serde_json::json!({"email":email,"token":code,"type":"email"})),
        )
    }
    pub fn refresh(&self, tokens: &Tokens) -> Result<Tokens, String> {
        self.call(
            self.client
                .post(self.endpoint("/auth/v1/token?grant_type=refresh_token"))
                .json(&serde_json::json!({"refresh_token":tokens.refresh_token})),
        )
    }
    pub fn user(&self, tokens: &Tokens) -> Result<String, String> {
        #[derive(Deserialize)]
        struct User {
            id: String,
        }
        let u: User = self.call(
            self.client
                .get(self.endpoint("/auth/v1/user"))
                .bearer_auth(&tokens.access_token),
        )?;
        uuid(&u.id)
            .then_some(u.id)
            .ok_or("Invalid authenticated user identity".into())
    }
    pub fn playlist(
        &self,
        tokens: &Tokens,
        id: &str,
        name: &str,
        manifest: Option<&crate::portable_set::Manifest>,
    ) -> Result<crate::portable_set::Manifest, String> {
        #[derive(Deserialize)]
        struct Reply {
            account: String,
            manifest: crate::portable_set::Manifest,
        }
        let request = self
            .client
            .post(self.endpoint("/rest/v1/rpc/drdj_named_set"))
            .bearer_auth(&tokens.access_token)
            .json(&serde_json::json!({"p_name":name,"p_manifest":manifest}));
        let reply: Option<Reply> = self.call(request)?;
        let reply = reply.ok_or("No published set with that name")?;
        if reply.account != id || reply.manifest.name != name {
            return Err("Unexpected playlist owner or name".into());
        }
        reply.manifest.validate()?;
        if reply.manifest.entries.iter().any(|e| e.media.is_some()) {
            return Err("Unexpected remote media reference".into());
        }
        Ok(reply.manifest)
    }
    pub fn playlist_names(
        &self,
        tokens: &Tokens,
        id: &str,
        after: Option<&str>,
    ) -> Result<Vec<String>, String> {
        #[derive(Deserialize)]
        struct Reply {
            account: String,
            names: Vec<String>,
        }
        let reply: Reply = self.call(
            self.client
                .post(self.endpoint("/rest/v1/rpc/drdj_list_named_sets"))
                .bearer_auth(&tokens.access_token)
                .json(&serde_json::json!({"p_after": after})),
        )?;
        if reply.account != id
            || reply.names.len() > 33
            || reply.names.iter().any(|name| {
                name.is_empty()
                    || name.len() > 256
                    || name.trim() != name
                    || name.chars().any(char::is_control)
            })
            || reply.names.windows(2).any(|names| names[0] >= names[1])
            || after.is_some_and(|cursor| {
                reply
                    .names
                    .first()
                    .is_some_and(|first| first.as_str() <= cursor)
            })
        {
            return Err("Invalid cloud set list".into());
        }
        Ok(reply.names)
    }
    pub fn exchange(
        &self,
        tokens: &Tokens,
        user: &str,
        device: &str,
        pending: Option<(i64, Session)>,
    ) -> Result<Option<Remote>, String> {
        let request=self.client.post(self.endpoint("/rest/v1/rpc/drdj_sync_mixer")).bearer_auth(&tokens.access_token)
            .json(&serde_json::json!({"p_device":device,"p_changed_ms":pending.as_ref().map(|p|p.0),"p_payload":pending.as_ref().map(|p|p.1)}));
        let remote: Option<Remote> = self.call(request)?;
        if let Some(r) = &remote {
            if r.account != user
                || !uuid(&r.device)
                || r.changed_ms <= 0
                || r.changed_ms > chrono::Utc::now().timestamp_millis().saturating_add(300000)
            {
                return Err("Invalid remote owner, device, or clock".into());
            }
            r.payload.validate()?;
        }
        Ok(remote)
    }
}
pub(super) fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
            }
        })
}
