// Implementing the SideStore Anisette v3 protocol

use std::{
    collections::HashMap,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::adi_proxy::LOOKUP_CLIENT_INFO;
use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose;
use chrono::{DateTime, SubsecRound, Utc};
use futures_util::{SinkExt, stream::StreamExt};
use log::{debug, warn};
use plist::{Data, Dictionary};
use reqwest::{Client, ClientBuilder, RequestBuilder};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use tokio::time::timeout;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use uuid::Uuid;

use crate::{
    AnisetteError, CURRENT_MAC_CLIENT_INFO, CURRENT_MAC_USER_AGENT,
    anisette_headers_provider::AnisetteHeadersProvider,
};

const SERVER_LIST_URL: &str = "https://servers.sidestore.io/servers.json";

const PROVISIONING_LIMIT: Duration = Duration::from_secs(20);
const FALLBACK_LIMIT: Duration = Duration::from_secs(40);
/// Each one costs several requests to Apple.
const MAX_NEW_IDENTITIES: usize = 3;
/// Long enough for a sign-in or an install to keep the identity it started with.
const STAND_IN_FOR: Duration = Duration::from_secs(10 * 60);
/// Raise it when Apple refuses the identities made so far: they are then replaced, and every
/// account has to sign in again. 1: Apple wants the headers of a current Xcode.
const STATE_VERSION: u32 = 1;

/// The server that took over from one that failed.
#[derive(Clone)]
struct StandIn {
    replaces: String,
    url: String,
    since: Instant,
}

static STAND_IN: Mutex<Option<StandIn>> = Mutex::new(None);

fn plist_to_string<T: serde::Serialize>(value: &T) -> Result<String, plist::Error> {
    plist_to_buf(value).map(|val| String::from_utf8(val).unwrap())
}

fn plist_to_buf<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, plist::Error> {
    let mut buf: Vec<u8> = Vec::new();
    let writer = Cursor::new(&mut buf);
    plist::to_writer_xml(writer, &value)?;
    Ok(buf)
}

fn bin_serialize<S>(x: &[u8], s: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    s.serialize_bytes(x)
}

fn bin_serialize_opt<S>(x: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    x.clone().map(|i| Data::new(i)).serialize(s)
}

fn bin_deserialize_opt<'de, D>(d: D) -> Result<Option<Vec<u8>>, D::Error>
where
    D: Deserializer<'de>,
{
    let s: Option<Data> = Deserialize::deserialize(d)?;
    Ok(s.map(|i| i.into()))
}

fn bin_deserialize_16<'de, D>(d: D) -> Result<[u8; 16], D::Error>
where
    D: Deserializer<'de>,
{
    let s: Data = Deserialize::deserialize(d)?;
    let s: Vec<u8> = s.into();
    Ok(s.try_into().unwrap())
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        write!(&mut s, "{:02x}", b).unwrap();
    }
    s
}
fn base64_encode(data: &[u8]) -> String {
    general_purpose::STANDARD.encode(data)
}

/// Reads a text field of a section of one of Apple's provisioning answers.
fn apple_field(answer: &str, section: &str, key: &str) -> Result<String, AnisetteError> {
    plist::Value::from_reader(Cursor::new(answer))?
        .as_dictionary()
        .and_then(|answer| answer.get(section)?.as_dictionary()?.get(key)?.as_string())
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("Apple's provisioning answer has no {key}").into())
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AnisetteServer {
    pub name: String,
    pub address: String,
}

#[derive(Deserialize)]
struct ServerList {
    servers: Vec<AnisetteServer>,
}

/// The public servers that were seen to make an identity that Apple accepts.
pub fn working_servers() -> Vec<AnisetteServer> {
    serde_json::from_str::<ServerList>(include_str!("../servers.json"))
        .expect("servers.json is valid")
        .servers
}

/// Every public server known to SideStore. Those without HTTPS are left out: anyone on the
/// way could read the identity.
async fn public_servers() -> Result<Vec<AnisetteServer>, AnisetteError> {
    // Unlike `make_reqwest`, this checks certificates: the list decides who gets the identity.
    let list = ClientBuilder::new()
        .timeout(Duration::from_secs(10))
        .build()?
        .get(SERVER_LIST_URL)
        .send()
        .await?
        .error_for_status()?
        .json::<ServerList>()
        .await?;
    Ok(usable_servers(list.servers))
}

fn usable_servers(mut servers: Vec<AnisetteServer>) -> Vec<AnisetteServer> {
    servers.retain(|server| server.address.starts_with("https://"));
    for server in &mut servers {
        server.address.truncate(server.address.trim_end_matches('/').len());
    }
    servers
}

#[derive(Deserialize)]
struct AnisetteClientInfo {
    client_info: String,
    user_agent: String,
}

#[derive(Serialize, Deserialize)]
pub struct AnisetteState {
    /// Missing, so 0, in the files written before it existed.
    #[serde(default)]
    version: u32,
    #[serde(
        serialize_with = "bin_serialize",
        deserialize_with = "bin_deserialize_16"
    )]
    keychain_identifier: [u8; 16],
    #[serde(
        serialize_with = "bin_serialize_opt",
        deserialize_with = "bin_deserialize_opt"
    )]
    adi_pb: Option<Vec<u8>>,
    /// The identities made by servers that didn't accept `adi_pb`, by address. `adi_pb` is kept
    /// for the servers that do: Apple ties a session to it.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    adi_pb_by_server: HashMap<String, Data>,
}

impl Default for AnisetteState {
    fn default() -> Self {
        AnisetteState {
            version: STATE_VERSION,
            keychain_identifier: rand::random::<[u8; 16]>(),
            adi_pb: None,
            adi_pb_by_server: HashMap::new(),
        }
    }
}

impl AnisetteState {
    pub fn new() -> AnisetteState {
        AnisetteState::default()
    }

    /// The saved identity, or a new one if there is none that Apple still accepts. The file is
    /// only replaced once the new one is provisioned.
    fn load(path: &Path) -> AnisetteState {
        if AnisetteState::is_outdated(path) {
            warn!("Replacing the Anisette identity, which Apple no longer accepts");
            return AnisetteState::default();
        }
        plist::from_file(path).unwrap_or_default()
    }

    /// Whether an identity is saved that Apple no longer accepts.
    pub(crate) fn is_outdated(path: &Path) -> bool {
        plist::from_file::<_, AnisetteState>(path).is_ok_and(|state| state.version < STATE_VERSION)
    }

    fn adi_pb_for(&self, url: &str) -> Option<&[u8]> {
        self.adi_pb_by_server
            .get(url)
            .map(AsRef::as_ref)
            .or(self.adi_pb.as_deref())
    }

    fn remember(&mut self, url: &str, adi_pb: Vec<u8>) {
        if self.adi_pb.is_none() {
            self.adi_pb = Some(adi_pb);
        } else {
            self.adi_pb_by_server
                .insert(url.to_string(), Data::new(adi_pb));
        }
    }

    fn md_lu(&self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(&self.keychain_identifier);
        hasher.finalize().into()
    }

    fn device_id(&self) -> String {
        Uuid::from_bytes(self.keychain_identifier).to_string()
    }
}
pub struct AnisetteClient {
    client_info: AnisetteClientInfo,
    url: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ProvisionBodyData {
    header: Dictionary,
    request: Dictionary,
}

#[derive(Debug)]
pub struct AnisetteData {
    machine_id: String,
    one_time_password: String,
    routing_info: String,
    device_description: String,
    user_agent: String,
    local_user_id: String,
    device_unique_identifier: String,
}

impl AnisetteData {
    /// What a server would answer, for the identity of this Mac.
    #[cfg(target_os = "macos")]
    pub(crate) fn of_this_mac(
        device_id: String,
        machine_id: String,
        one_time_password: String,
    ) -> AnisetteData {
        AnisetteData {
            machine_id,
            one_time_password,
            routing_info: "17106176".to_string(),
            device_description: CURRENT_MAC_CLIENT_INFO.to_string(),
            user_agent: CURRENT_MAC_USER_AGENT.to_string(),
            local_user_id: encode_hex(&Sha256::digest(&device_id)),
            device_unique_identifier: device_id,
        }
    }

    pub fn get_headers(&self, serial: String) -> HashMap<String, String> {
        let dt: DateTime<Utc> = Utc::now().round_subsecs(0);

        HashMap::from_iter(
            [
                (
                    "X-Apple-I-Client-Time".to_string(),
                    dt.format("%+").to_string().replace("+00:00", "Z"),
                ),
                ("X-Apple-I-SRL-NO".to_string(), serial),
                ("X-Apple-I-TimeZone".to_string(), "UTC".to_string()),
                ("X-Apple-Locale".to_string(), "en_US".to_string()),
                ("X-Apple-I-MD-RINFO".to_string(), self.routing_info.clone()),
                ("X-Apple-I-MD-LU".to_string(), self.local_user_id.clone()),
                (
                    "X-Mme-Device-Id".to_string(),
                    self.device_unique_identifier.clone(),
                ),
                ("X-Apple-I-MD".to_string(), self.one_time_password.clone()),
                ("X-Apple-I-MD-M".to_string(), self.machine_id.clone()),
                (
                    "X-Mme-Client-Info".to_string(),
                    self.device_description.clone(),
                ),
                ("User-Agent".to_string(), self.user_agent.clone()),
            ]
            .into_iter(),
        )
    }
}

/// Old Mac OS X (10.12.6: 403 on the 2FA endpoints) or an OS written "macOS" (503 on SRP login).
fn is_refused_mac(client_info: &str) -> bool {
    let mut os = client_info.split('<').nth(2).unwrap_or("").split(';');
    match os.next() {
        Some("macOS") => true,
        Some("Mac OS X") => os
            .next()
            .and_then(|version| version.split('.').next())
            .and_then(|major| major.parse::<u32>().ok())
            .is_some_and(|major| major < 11),
        _ => false,
    }
}

fn make_reqwest() -> Result<Client, AnisetteError> {
    Ok(ClientBuilder::new()
        .http1_title_case_headers()
        .danger_accept_invalid_certs(true) // TODO: pin the apple certificate
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .build()?)
}

impl AnisetteClient {
    pub async fn new(url: String) -> Result<AnisetteClient, AnisetteError> {
        let path = format!("{}/v3/client_info", url);
        let http_client = make_reqwest()?;
        let mut client_info = http_client
            .get(path)
            .send()
            .await?
            .json::<AnisetteClientInfo>()
            .await?;
        if is_refused_mac(&client_info.client_info) {
            debug!(
                "Anisette server reports {}, presenting a current Mac instead",
                client_info.client_info
            );
            client_info = AnisetteClientInfo {
                client_info: CURRENT_MAC_CLIENT_INFO.to_string(),
                user_agent: CURRENT_MAC_USER_AGENT.to_string(),
            };
        }
        Ok(AnisetteClient { client_info, url })
    }

    fn build_apple_request(
        &self,
        state: &AnisetteState,
        builder: RequestBuilder,
        client_info: &str,
    ) -> RequestBuilder {
        let dt: DateTime<Utc> = Utc::now().round_subsecs(0);

        builder
            .header("X-Mme-Client-Info", client_info)
            .header("User-Agent", &self.client_info.user_agent)
            .header("Content-Type", "text/x-xml-plist")
            .header("Accept", "text/x-xml-plist")
            .header("X-Apple-Client-App-Name", "Xcode")
            .header("X-Apple-I-Client-Bundle-Id", "com.apple.dt.Xcode")
            .header("X-Xcode-Version", "27.0 (27A5218g)")
            .header("X-Apple-App-Info", "com.apple.gs.xcode.auth")
            .header("X-Apple-I-SRL-NO", "C02000000000")
            .header("Connection", "close")
            .header("X-Apple-I-MD-LU", encode_hex(&state.md_lu()))
            .header("X-Mme-Device-Id", state.device_id())
            .header("X-Apple-I-Client-Time", dt.format("%+").to_string())
            .header("X-Apple-I-TimeZone", "UTC")
            .header("X-Apple-Locale", "en_US")
    }

    pub async fn get_headers(
        &self,
        state: &AnisetteState,
        adi_pb: &[u8],
    ) -> Result<AnisetteData, AnisetteError> {
        let path = format!("{}/v3/get_headers", self.url);
        let http_client = make_reqwest()?;

        #[derive(Serialize)]
        struct GetHeadersBody {
            identifier: String,
            adi_pb: String,
        }
        let body = GetHeadersBody {
            identifier: base64_encode(&state.keychain_identifier),
            adi_pb: base64_encode(adi_pb),
        };

        #[derive(Deserialize)]
        #[serde(tag = "result")]
        enum AnisetteHeaders {
            GetHeadersError {
                message: String,
            },
            Headers {
                #[serde(rename = "X-Apple-I-MD-M")]
                machine_id: String,
                #[serde(rename = "X-Apple-I-MD")]
                one_time_password: String,
                #[serde(rename = "X-Apple-I-MD-RINFO")]
                routing_info: String,
            },
        }

        let headers = http_client
            .post(path)
            .json(&body)
            .send()
            .await?
            .json::<AnisetteHeaders>()
            .await?;
        match headers {
            AnisetteHeaders::GetHeadersError { message } => {
                if message.contains("-45061") {
                    Err(AnisetteError::AnisetteNotProvisioned)
                } else {
                    Err(anyhow::anyhow!("Unknown error {message}").into())
                }
            }
            AnisetteHeaders::Headers {
                machine_id,
                one_time_password,
                routing_info,
            } => Ok(AnisetteData {
                machine_id,
                one_time_password,
                routing_info,
                device_description: self.client_info.client_info.clone(),
                user_agent: self.client_info.user_agent.clone(),
                local_user_id: encode_hex(&state.md_lu()),
                device_unique_identifier: state.device_id(),
            }),
        }
    }

    /// Creates an identity that this server accepts, and returns its `adi_pb`.
    pub async fn provision(&self, state: &AnisetteState) -> Result<Vec<u8>, AnisetteError> {
        debug!("Provisioning Anisette");
        let http_client = make_reqwest()?;
        let resp = self
            .build_apple_request(
                &state,
                http_client.get("https://gsa.apple.com/grandslam/GsService2/lookup"),
                LOOKUP_CLIENT_INFO,
            )
            .send()
            .await?;
        let text = resp.text().await?;

        let start_provisioning_url = apple_field(&text, "urls", "midStartProvisioning")?;
        let end_provisioning_url = apple_field(&text, "urls", "midFinishProvisioning")?;
        debug!(
            "Got provisioning urls: {} and {}",
            start_provisioning_url, end_provisioning_url
        );

        let provision_ws_url =
            format!("{}/v3/provisioning_session", self.url).replacen("http", "ws", 1);
        let (mut connection, _) = connect_async(&provision_ws_url).await?;

        #[derive(Deserialize)]
        #[serde(tag = "result")]
        enum ProvisionInput {
            GiveIdentifier,
            GiveStartProvisioningData,
            GiveEndProvisioningData {
                #[allow(dead_code)] // it's not even dead, rust just has problems
                cpim: String,
            },
            ProvisioningSuccess {
                #[allow(dead_code)] // it's not even dead, rust just has problems
                adi_pb: String,
            },
        }

        loop {
            let Some(data) = connection.next().await else {
                return Err(anyhow::anyhow!("{} ended the provisioning early", self.url).into());
            };
            let data = data?;
            if data.is_text() {
                let txt = data.to_text()?;
                let msg: ProvisionInput = serde_json::from_str(txt)?;
                match msg {
                    ProvisionInput::GiveIdentifier => {
                        #[derive(Serialize)]
                        struct Identifier {
                            identifier: String, // base64
                        }
                        let identifier = Identifier {
                            identifier: base64_encode(&state.keychain_identifier),
                        };
                        connection
                            .send(Message::Text(serde_json::to_string(&identifier)?.into()))
                            .await?;
                    }
                    ProvisionInput::GiveStartProvisioningData => {
                        let http_client = make_reqwest()?;
                        let body_data = ProvisionBodyData {
                            header: Dictionary::new(),
                            request: Dictionary::new(),
                        };
                        let resp = self
                            .build_apple_request(
                                state,
                                http_client.post(&start_provisioning_url),
                                &self.client_info.client_info,
                            )
                            .body(plist_to_string(&body_data)?)
                            .send()
                            .await?;
                        let text = resp.text().await?;

                        debug!("GiveStartProvisioningData");
                        #[derive(Serialize)]
                        struct Spim {
                            spim: String, // base64
                        }
                        let spim = Spim {
                            spim: apple_field(&text, "Response", "spim")?,
                        };
                        connection
                            .send(Message::Text(serde_json::to_string(&spim)?.into()))
                            .await?;
                    }
                    ProvisionInput::GiveEndProvisioningData { cpim } => {
                        let http_client = make_reqwest()?;
                        let body_data = ProvisionBodyData {
                            header: Dictionary::new(),
                            request: Dictionary::from_iter([("cpim", cpim)].into_iter()),
                        };
                        let resp = self
                            .build_apple_request(
                                state,
                                http_client.post(&end_provisioning_url),
                                &self.client_info.client_info,
                            )
                            .body(plist_to_string(&body_data)?)
                            .send()
                            .await?;
                        let text = resp.text().await?;

                        debug!("GiveEndProvisioningData");

                        #[derive(Serialize)]
                        struct EndProvisioning {
                            ptm: String,
                            tk: String,
                        }
                        let end_provisioning = EndProvisioning {
                            ptm: apple_field(&text, "Response", "ptm")?,
                            tk: apple_field(&text, "Response", "tk")?,
                        };
                        connection
                            .send(Message::Text(
                                serde_json::to_string(&end_provisioning)?.into(),
                            ))
                            .await?;
                    }
                    ProvisionInput::ProvisioningSuccess { adi_pb } => {
                        debug!("ProvisioningSuccess");
                        connection.close(None).await.ok();
                        return general_purpose::STANDARD
                            .decode(adi_pb.trim())
                            .map_err(|e| anyhow::Error::from(e).into());
                    }
                }
            }
        }
    }
}

pub struct RemoteAnisetteProviderV3 {
    url: String,
    configuration_path: PathBuf,
    serial: String,
}

impl RemoteAnisetteProviderV3 {
    pub fn new(
        url: String,
        configuration_path: PathBuf,
        serial: String,
    ) -> RemoteAnisetteProviderV3 {
        RemoteAnisetteProviderV3 {
            url,
            configuration_path,
            serial,
        }
    }

    async fn headers_from(
        &self,
        url: &str,
        state: &mut AnisetteState,
        may_provision: bool,
    ) -> Result<HashMap<String, String>, AnisetteError> {
        let client = AnisetteClient::new(url.to_string()).await?;
        let known = match state.adi_pb_for(url) {
            Some(adi_pb) => client.get_headers(state, adi_pb).await,
            None => Err(AnisetteError::AnisetteNotProvisioned),
        };
        let data = match known {
            Err(AnisetteError::AnisetteNotProvisioned) if may_provision => {
                let adi_pb = timeout(PROVISIONING_LIMIT, client.provision(state))
                    .await
                    .map_err(|_| anyhow::anyhow!("{url} took too long to provision"))??;
                let data = client.get_headers(state, &adi_pb).await?;
                state.remember(url, adi_pb);
                plist::to_file_xml(self.configuration_path.join("state.plist"), state)?;
                data
            }
            result => result?,
        };
        Ok(data.get_headers(self.serial.clone()))
    }

    /// Asks the servers in order, and returns the first that answers with its headers. One that
    /// accepts the current identity is preferred: a new one may end the user's session.
    async fn headers_from_any(
        &self,
        urls: &[String],
        state: &mut AnisetteState,
    ) -> Option<(String, HashMap<String, String>)> {
        let has_no_identity = state.adi_pb.is_none();
        let mut reachable = Vec::new();
        for url in urls {
            match self.headers_from(url, state, has_no_identity).await {
                Ok(headers) => return Some((url.clone(), headers)),
                Err(AnisetteError::AnisetteNotProvisioned) => reachable.push(url),
                Err(e) => debug!("Anisette server {url} failed: {e}"),
            }
        }
        for url in reachable.into_iter().take(MAX_NEW_IDENTITIES) {
            match self.headers_from(url, state, true).await {
                Ok(headers) => return Some((url.clone(), headers)),
                Err(e) => debug!("Anisette server {url} failed: {e}"),
            }
        }
        None
    }

    /// Asks the chosen server, then the ones that are known to work, then any other public one.
    async fn headers_from_others(
        &self,
        failed: &str,
        state: &mut AnisetteState,
    ) -> Option<(String, HashMap<String, String>)> {
        let mut urls = vec![self.url.clone()];
        urls.extend(working_servers().into_iter().map(|server| server.address));
        urls.retain(|url| url != failed);
        let found = self.headers_from_any(&urls, state).await;
        if found.is_some() {
            return found;
        }

        let mut public: Vec<String> = match public_servers().await {
            Ok(servers) => servers.into_iter().map(|server| server.address).collect(),
            Err(e) => {
                warn!("Can't download the list of Anisette servers: {e}");
                return None;
            }
        };
        public.retain(|url| url != failed && !urls.contains(url));
        self.headers_from_any(&public, state).await
    }
}

#[async_trait]
impl AnisetteHeadersProvider for RemoteAnisetteProviderV3 {
    async fn get_anisette_headers(
        &mut self,
        _skip_provisioning: bool,
    ) -> Result<HashMap<String, String>, AnisetteError> {
        fs::create_dir_all(&self.configuration_path)?;
        let mut state = AnisetteState::load(&self.configuration_path.join("state.plist"));

        let stand_in = STAND_IN.lock().unwrap().clone().filter(|stand_in| {
            stand_in.replaces == self.url && stand_in.since.elapsed() < STAND_IN_FOR
        });
        let first = stand_in.map_or_else(|| self.url.clone(), |stand_in| stand_in.url);
        let error = match self.headers_from(&first, &mut state, true).await {
            Ok(headers) => return Ok(headers),
            Err(e) => e,
        };

        warn!("Anisette server {first} failed, trying another one: {error}");
        let others = self.headers_from_others(&first, &mut state);
        let Ok(Some((url, headers))) = timeout(FALLBACK_LIMIT, others).await else {
            return Err(error);
        };
        warn!("Using Anisette server {url}");
        *STAND_IN.lock().unwrap() = (url != self.url).then(|| StandIn {
            replaces: self.url.clone(),
            url,
            since: Instant::now(),
        });
        Ok(headers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_ANISETTE_URL;
    use log::info;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    #[tokio::test]
    async fn fetch_anisette_remote_v3() -> Result<(), AnisetteError> {
        crate::tests::init_logger();

        let mut provider = RemoteAnisetteProviderV3::new(
            DEFAULT_ANISETTE_URL.to_string(),
            "anisette_test".into(),
            "0".to_string(),
        );
        info!(
            "Remote headers: {:?}",
            (&mut provider as &mut dyn AnisetteHeadersProvider)
                .get_authentication_headers()
                .await?
        );
        Ok(())
    }

    /// A server that answers `client_info`, and `get_headers` with the given JSON.
    fn server(get_headers: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = BufReader::new(stream.unwrap());
                let (mut path, mut length) = (String::new(), 0);
                stream.read_line(&mut path).unwrap();
                loop {
                    let mut line = String::new();
                    stream.read_line(&mut line).unwrap();
                    let line = line.trim().to_ascii_lowercase();
                    if let Some(value) = line.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    if line.is_empty() {
                        break;
                    }
                }
                stream.read_exact(&mut vec![0; length]).unwrap();
                let body = if path.contains("client_info") {
                    r#"{"client_info":"a","user_agent":"b"}"#
                } else {
                    get_headers
                };
                write!(
                    stream.get_mut(),
                    "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        url
    }

    #[tokio::test]
    async fn a_server_that_accepts_the_identity_replaces_one_that_failed() {
        let blocked = server("<html>Checking your browser</html>");
        let foreign = server(r#"{"result":"GetHeadersError","message":"(-45061)"}"#);
        let compatible = server(
            r#"{"result":"Headers","X-Apple-I-MD-M":"m","X-Apple-I-MD":"o","X-Apple-I-MD-RINFO":"r"}"#,
        );
        let mut state = AnisetteState::new();
        state.remember(&blocked, vec![1]);

        let provider = RemoteAnisetteProviderV3::new(blocked.clone(), "".into(), "0".into());
        let (url, headers) = provider
            .headers_from_any(&[blocked, foreign, compatible.clone()], &mut state)
            .await
            .unwrap();

        assert_eq!(url, compatible);
        assert_eq!(headers["X-Apple-I-MD-M"], "m");
        assert!(state.adi_pb_by_server.is_empty());
    }

    #[test]
    fn a_new_identity_does_not_replace_the_first() {
        let mut state = AnisetteState::new();
        state.remember("https://a", vec![1]);
        let mut old_format = Vec::new();
        plist::to_writer_xml(&mut old_format, &state).unwrap();
        assert!(!String::from_utf8_lossy(&old_format).contains("adi_pb_by_server"));

        let mut state: AnisetteState = plist::from_bytes(&old_format).unwrap();
        state.remember("https://b", vec![2]);
        let mut file = Vec::new();
        plist::to_writer_xml(&mut file, &state).unwrap();
        let state: AnisetteState = plist::from_bytes(&file).unwrap();

        assert_eq!(state.adi_pb_for("https://a"), Some(&[1][..]));
        assert_eq!(state.adi_pb_for("https://b"), Some(&[2][..]));
    }

    #[test]
    fn an_identity_from_before_the_version_is_replaced_and_a_current_one_is_kept() {
        let path = std::env::temp_dir().join(format!("anisette-state-{}", std::process::id()));
        let mut state = AnisetteState::new();
        state.remember("https://a", vec![1]);

        plist::to_file_xml(&path, &state).unwrap();
        let kept = AnisetteState::load(&path);
        assert!(!AnisetteState::is_outdated(&path));

        let mut old = plist::Value::from_file(&path).unwrap();
        old.as_dictionary_mut().unwrap().remove("version").unwrap();
        old.to_file_xml(&path).unwrap();
        let replaced = AnisetteState::load(&path);
        assert!(AnisetteState::is_outdated(&path));
        fs::remove_file(&path).unwrap();
        assert!(!AnisetteState::is_outdated(&path));

        assert_eq!(kept.adi_pb_for("https://a"), Some(&[1][..]));
        assert_eq!(kept.keychain_identifier, state.keychain_identifier);
        assert_eq!(replaced.adi_pb_for("https://a"), None);
        assert_ne!(replaced.keychain_identifier, state.keychain_identifier);
        assert_eq!(replaced.version, STATE_VERSION);
    }

    #[test]
    fn the_servers_that_work_can_be_used_and_include_the_default() {
        let servers = working_servers();
        assert!(servers.iter().any(|server| server.address == DEFAULT_ANISETTE_URL));
        assert_eq!(usable_servers(servers.clone()), servers);
    }

    #[test]
    fn only_servers_with_https_are_offered() {
        let server = |address: &str| AnisetteServer {
            name: "x".to_string(),
            address: address.to_string(),
        };
        assert_eq!(
            usable_servers(vec![server("http://1.2.3.4:6969"), server("https://a.example/")]),
            [server("https://a.example")]
        );
    }
}
