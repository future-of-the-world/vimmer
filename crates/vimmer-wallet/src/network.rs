use super::{Account, Network, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::HashMap;
use std::{
    fmt,
    str::FromStr,
    thread,
    time::{Duration, Instant},
};
use ton_core::{cell::TonHash, types::TonAddress};
use ureq::http::HeaderValue;

const SCALE: u128 = 1_000_000_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Gram(pub(crate) u128);

impl Gram {
    pub fn nanograms(self) -> u128 {
        self.0
    }

    pub(crate) fn plus(self, other: Self) -> Result<Self> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or_else(|| "amount overflow".into())
    }
}

impl Serialize for Gram {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

// TON Center encodes balances as decimal strings and fee fields as integers.
// Neither may be rounded through a floating point representation.
impl<'de> Deserialize<'de> for Gram {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Nanos {
            Integer(u64),
            Digits(String),
        }
        match Nanos::deserialize(deserializer)? {
            Nanos::Integer(n) => Ok(Self(n.into())),
            Nanos::Digits(s) if s.bytes().all(|b| b.is_ascii_digit()) => {
                s.parse().map(Self).map_err(serde::de::Error::custom)
            }
            _ => Err(serde::de::Error::custom("invalid nanogram value")),
        }
    }
}

impl fmt::Display for Gram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&format!("{}.{:09}", self.0 / SCALE, self.0 % SCALE))
    }
}

impl FromStr for Gram {
    type Err = Box<dyn std::error::Error>;
    fn from_str(s: &str) -> Result<Self> {
        let (whole, fraction) = s.split_once('.').unwrap_or((s, ""));
        if whole.is_empty()
            || s.ends_with('.')
            || fraction.len() > 9
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return Err("expected a decimal GRAM amount with at most 9 fractional digits".into());
        }
        let nanos: u128 = format!("{whole}{fraction:0<9}")
            .parse()
            .map_err(|_| "Amount exceeds the TON coin limit.")?;
        if nanos == 0 || nanos >= 1 << 120 {
            return Err("Amount must be positive and below the TON coin limit.".into());
        }
        Ok(Self(nanos))
    }
}

#[derive(Deserialize)]
pub struct State {
    pub balance: Gram,
    pub status: Status,
    #[serde(default)]
    pub(crate) suspended: bool,
    pub(crate) code: Option<String>,
    pub(crate) data: Option<String>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Active,
    #[serde(alias = "uninit")]
    Uninitialized,
    Frozen,
}
impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Active => "active",
            Self::Uninitialized => "uninitialized",
            Self::Frozen => "frozen",
        })
    }
}

#[derive(Serialize)]
pub(crate) struct Estimate<'a> {
    pub address: &'a str,
    pub body: String,
    pub ignore_chksig: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub init_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub init_data: Option<String>,
}

#[derive(Deserialize)]
struct EstimateResult {
    source_fees: Fees,
}

#[derive(Deserialize)]
struct Fees {
    in_fwd_fee: Gram,
    storage_fee: Gram,
    gas_fee: Gram,
    fwd_fee: Gram,
}

impl Fees {
    fn total(self) -> Result<Gram> {
        self.in_fwd_fee
            .plus(self.storage_fee)?
            .plus(self.gas_fee)?
            .plus(self.fwd_fee)
    }
}

#[derive(Deserialize)]
struct WalletStates {
    wallets: Vec<WalletState>,
}

#[derive(Deserialize)]
struct WalletState {
    address: TonAddress,
    #[serde(flatten)]
    summary: WalletSummary,
}

#[derive(Default, Clone, Copy, Deserialize)]
pub struct WalletSummary {
    pub balance: Option<Gram>,
    // An indexer can report a publication, but cannot verify local ownership.
    pub pq_keys_published: Option<bool>,
    #[serde(rename = "status")]
    pub state: Option<Status>,
    #[serde(skip)]
    pub issue: Option<ProviderIssue>,
}

impl WalletSummary {
    pub fn quantum_status(&self, account: &Account) -> Result<bool> {
        self.pq_keys_published.ok_or_else(|| {
            format!(
                "Cannot check quantum backup for {} ({}).\n\nReason:  {}",
                account.name,
                account.network.name(),
                self.issue.unwrap_or(ProviderIssue::Missing)
            )
            .into()
        })
    }
}

// Preserve the reason for partial failures without exposing response bodies or URLs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderIssue {
    Http(u16),
    Timeout,
    Connection,
    InvalidResponse,
    Duplicate,
    Missing,
    Request,
}

impl From<ureq::Error> for ProviderIssue {
    fn from(error: ureq::Error) -> Self {
        match error {
            ureq::Error::StatusCode(code) => Self::Http(code),
            ureq::Error::Timeout(_) => Self::Timeout,
            ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => {
                Self::Connection
            }
            ureq::Error::Json(_) | ureq::Error::BodyExceedsLimit(_) => Self::InvalidResponse,
            _ => Self::Request,
        }
    }
}

impl ProviderIssue {
    fn cause(error: &(dyn std::error::Error + 'static)) -> Self {
        error
            .downcast_ref::<Self>()
            .copied()
            .unwrap_or(Self::Request)
    }
}

impl std::error::Error for ProviderIssue {}
impl fmt::Display for ProviderIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Http(429) => {
                "TON Center rate limit reached (HTTP 429). Wait before the next lookup."
            }
            Self::Http(code) => return write!(f, "TON Center returned HTTP {code}."),
            Self::Timeout => "TON Center timed out. Check connectivity before the next lookup.",
            Self::Connection => "Cannot reach TON Center. Check your internet connection.",
            Self::InvalidResponse => "TON Center returned an unreadable or oversized response.",
            Self::Duplicate => "TON Center returned duplicate records for this address.",
            Self::Missing => "TON Center did not report this field.",
            Self::Request => {
                "TON Center request failed. Check connectivity and service availability."
            }
        })
    }
}

#[derive(Serialize)]
struct Broadcast<'a> {
    boc: &'a str,
}

#[derive(Deserialize)]
pub(crate) struct BroadcastResult {
    pub message_hash: TonHash,
    pub message_hash_norm: TonHash,
}

#[derive(Deserialize)]
pub(crate) struct Transactions {
    pub transactions: Vec<Transaction>,
}

#[derive(Deserialize)]
pub(crate) struct Transaction {
    pub account: TonAddress,
    pub hash: TonHash,
    pub emulated: bool,
    pub finality: String,
    pub description: Description,
    pub in_msg: Option<Inbound>,
    pub out_msgs: Vec<Outbound>,
}

#[derive(Deserialize)]
pub(crate) struct Description {
    pub aborted: bool,
    pub action: Option<ActionPhase>,
}

#[derive(Deserialize)]
pub(crate) struct ActionPhase {
    pub tot_actions: u32,
    pub skipped_actions: u32,
    pub msgs_created: u32,
}

#[derive(Deserialize)]
pub(crate) struct Inbound {
    pub hash_norm: Option<TonHash>,
    pub hash: TonHash,
    pub message_content: MessageContent,
}

#[derive(Deserialize)]
pub(crate) struct MessageContent {
    pub hash: TonHash,
}

#[derive(Deserialize)]
pub(crate) struct Outbound {
    pub source: Option<TonAddress>,
    pub destination: Option<TonAddress>,
    pub bounced: Option<bool>,
    pub message_content: Option<MessageContent>,
    pub value: Option<Gram>,
}

// Keep repeated address parameters below common 8 KiB request-line limits.
// A failed batch must not erase another network's results or turn missing balances into zero.
fn batch_summaries(
    index: &[Account],
    mut fetch: impl FnMut(Network, &[&Account]) -> Result<WalletStates>,
) -> (Vec<WalletSummary>, Vec<usize>) {
    let mut missing = Vec::new();
    let mut summaries = vec![WalletSummary::default(); index.len()];
    for network in [Network::Mainnet, Network::Testnet] {
        let positions: Vec<_> = index
            .iter()
            .enumerate()
            .filter_map(|(i, a)| (a.network == network).then_some(i))
            .collect();
        for chunk in positions.chunks(100) {
            let accounts: Vec<_> = chunk.iter().map(|&i| &index[i]).collect();
            let response = match fetch(network, &accounts) {
                Ok(response) => response,
                Err(error) => {
                    let cause = ProviderIssue::cause(error.as_ref());
                    for &i in chunk {
                        summaries[i].issue = Some(cause);
                    }
                    continue;
                }
            };
            let mut by_address = HashMap::new();
            for row in response.wallets {
                by_address
                    .entry(row.address)
                    .and_modify(|v| {
                        *v = WalletSummary {
                            issue: Some(ProviderIssue::Duplicate),
                            ..Default::default()
                        }
                    })
                    .or_insert(row.summary);
            }
            for &i in chunk {
                if let Ok(key) = index[i].address.parse::<TonAddress>() {
                    match by_address.get(&key) {
                        Some(summary) => summaries[i] = *summary,
                        None => missing.push(i),
                    }
                }
            }
        }
    }
    (summaries, missing)
}

// Only a successful batch can identify omitted accounts. Do not retry failed
// batches or resolve conflicting duplicate rows by silently picking a balance.
fn fill_missing(
    index: &[Account],
    (mut summaries, missing): (Vec<WalletSummary>, Vec<usize>),
    mut state: impl FnMut(&Account) -> Result<State>,
) -> Vec<WalletSummary> {
    for i in missing {
        match state(&index[i]) {
            Err(error) => summaries[i].issue = Some(ProviderIssue::cause(error.as_ref())),
            Ok(account) => {
                summaries[i].state = Some(account.status);
                summaries[i].balance = Some(account.balance);
                // Address information doesn't report published commitments for active wallets.
                if matches!(account.status, Status::Uninitialized) && !account.suspended {
                    summaries[i].pq_keys_published = Some(false);
                }
            }
        }
    }
    summaries
}

const MAINNET_KEY: &str = "VIMMER_TONCENTER_MAINNET_API_KEY";
const TESTNET_KEY: &str = "VIMMER_TONCENTER_TESTNET_API_KEY";
const ANONYMOUS_INTERVAL: Duration = Duration::from_millis(1500);
// Match the authenticated pacing used by ton/chain/discovery.mjs.
const KEYED_INTERVAL: Duration = Duration::from_millis(110);
const BROADCAST: &str = "message";
type Response = std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>;

fn with_key<B>(
    request: ureq::RequestBuilder<B>,
    key: Option<&HeaderValue>,
) -> ureq::RequestBuilder<B> {
    match key {
        Some(value) => request.header("X-API-Key", value.clone()),
        None => request,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyWarning {
    Missing,
    Malformed,
    Rejected,
}

impl KeyWarning {
    pub fn message(self, network: Network) -> String {
        let variable = match network {
            Network::Mainnet => MAINNET_KEY,
            Network::Testnet => TESTNET_KEY,
        };
        let reason = match self {
            Self::Missing => "is not set",
            Self::Malformed => "is empty or malformed",
            Self::Rejected => "was rejected",
        };
        format!(
            "{variable} {reason}. Using anonymous TON Center requests on {}.",
            network.name()
        )
    }
}

struct Access {
    variable: &'static str,
    key: Option<HeaderValue>,
    warning: Option<KeyWarning>,
}

impl Access {
    fn load(
        variable: &'static str,
        read: &impl Fn(&'static str) -> Option<std::ffi::OsString>,
    ) -> Self {
        let raw = read(variable);
        let key = raw
            .as_ref()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
            .and_then(|s| HeaderValue::from_str(s).ok())
            .map(|mut value| {
                value.set_sensitive(true);
                value
            });
        let warning = if key.is_some() {
            None
        } else if raw.is_none() {
            Some(KeyWarning::Missing)
        } else {
            Some(KeyWarning::Malformed)
        };
        Self {
            variable,
            key,
            warning,
        }
    }
}

// No caller-supplied URLs, redirects or automatic retries of signed messages.
pub struct Toncenter {
    agent: ureq::Agent,
    next: Instant,
    mainnet: Access,
    testnet: Access,
    capture_warnings: bool,
}

impl Default for Toncenter {
    fn default() -> Self {
        Self::new(std::env::var_os)
    }
}

impl Toncenter {
    fn new(read: impl Fn(&'static str) -> Option<std::ffi::OsString>) -> Self {
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(12)))
            .build()
            .into();
        Self {
            agent,
            next: Instant::now(),
            mainnet: Access::load(MAINNET_KEY, &read),
            testnet: Access::load(TESTNET_KEY, &read),
            capture_warnings: false,
        }
    }

    fn request<T: DeserializeOwned>(
        &mut self,
        network: Network,
        path: &'static str,
        mut send: impl FnMut(&ureq::Agent, &str, Option<&HeaderValue>) -> Response,
    ) -> Result<T> {
        let (origin, access) = match network {
            Network::Mainnet => ("https://toncenter.com", &mut self.mainnet),
            Network::Testnet => ("https://testnet.toncenter.com", &mut self.testnet),
        };
        let variable = access.variable;
        let key = &mut access.key;
        if !self.capture_warnings
            && let Some(warning) = access.warning.take()
        {
            eprintln!("Warning: {}", warning.message(network));
        }
        let url = format!("{origin}/api/v3/{path}");
        loop {
            thread::sleep(self.next.saturating_duration_since(Instant::now()));
            self.next = Instant::now()
                + if key.is_some() {
                    KEYED_INTERVAL
                } else {
                    ANONYMOUS_INTERVAL
                };
            let result = Self::decode(send(&self.agent, &url, key.as_ref()));
            if let Err(ProviderIssue::Http(401 | 403)) = result
                && key.is_some()
            {
                *key = None;
                if self.capture_warnings && path != BROADCAST {
                    access.warning = Some(KeyWarning::Rejected);
                    continue;
                }
                if path == BROADCAST {
                    eprintln!(
                        "Warning: TON Center rejected {variable} on {}. The signed message was not retried.",
                        network.name()
                    );
                } else {
                    eprintln!(
                        "Warning: TON Center rejected {variable} on {}. Retrying anonymously.",
                        network.name()
                    );
                    continue;
                }
            }
            return Ok(result?);
        }
    }

    fn decode<T: DeserializeOwned>(response: Response) -> std::result::Result<T, ProviderIssue> {
        let mut response = response.map_err(ProviderIssue::from)?;
        if !response.status().is_success() {
            return Err(ProviderIssue::Http(response.status().as_u16()));
        }
        response
            .body_mut()
            .with_config()
            .limit(2_000_000)
            .read_json()
            .map_err(ProviderIssue::from)
    }

    pub(crate) fn get<T: DeserializeOwned, V: AsRef<str>>(
        &mut self,
        network: Network,
        path: &'static str,
        params: impl IntoIterator<Item = (&'static str, V)> + Clone,
    ) -> Result<T> {
        self.request(network, path, |agent, url, key| {
            with_key(agent.get(url), key)
                .query_pairs(params.clone())
                .call()
        })
    }

    pub(crate) fn post<T: DeserializeOwned>(
        &mut self,
        network: Network,
        path: &'static str,
        body: impl Serialize,
    ) -> Result<T> {
        self.request(network, path, |agent, url, key| {
            with_key(agent.post(url), key).send_json(&body)
        })
    }

    // Faster authenticated reads must not exhaust confirmation attempts before
    // the chain or indexer has had time to observe the submitted transaction.
    pub(crate) fn pace_poll(&mut self, network: Network) {
        let keyed = match network {
            Network::Mainnet => self.mainnet.key.is_some(),
            Network::Testnet => self.testnet.key.is_some(),
        };
        if keyed {
            self.next += ANONYMOUS_INTERVAL - KEYED_INTERVAL;
        }
    }

    // Use non-indexed state for authorization and fee estimation, not a potentially
    // stale sequence number from the indexed account overview.
    pub fn state(&mut self, account: &Account) -> Result<State> {
        self.address_state(account.network, &account.address)
    }

    pub(crate) fn address_state(&mut self, network: Network, address: &str) -> Result<State> {
        self.get(network, "addressInformation", [("address", address)])
    }

    pub(crate) fn estimate(&mut self, network: Network, request: Estimate<'_>) -> Result<Gram> {
        self.post::<EstimateResult>(network, "estimateFee", request)?
            .source_fees
            .total()
    }

    // A synchronization client serves one network and records warnings instead
    // of printing them. Live wallet operations retain their normal diagnostics.
    pub(crate) fn refresh(
        network: Network,
        accounts: &[Account],
    ) -> (Vec<WalletSummary>, Option<KeyWarning>) {
        let mut rpc = Self {
            capture_warnings: true,
            ..Self::default()
        };
        let summaries = rpc.summaries(accounts);
        let access = match network {
            Network::Mainnet => rpc.mainnet,
            Network::Testnet => rpc.testnet,
        };
        (summaries, access.warning)
    }

    pub fn balances(&mut self, index: &[Account]) -> Vec<Option<Gram>> {
        self.summaries(index)
            .into_iter()
            .map(|s| s.balance)
            .collect()
    }

    pub fn summaries(&mut self, index: &[Account]) -> Vec<WalletSummary> {
        let batch = batch_summaries(index, |network, accounts| {
            self.get(
                network,
                "walletStates",
                accounts.iter().map(|a| ("address", a.address.as_str())),
            )
        });
        fill_missing(index, batch, |account| self.state(account))
    }

    pub fn quantum_status(&mut self, account: &Account) -> Result<bool> {
        self.summaries(std::slice::from_ref(account))[0].quantum_status(account)
    }

    pub(crate) fn broadcast(&mut self, network: Network, boc: &str) -> Result<BroadcastResult> {
        self.post(network, BROADCAST, Broadcast { boc })
    }

    pub(crate) fn transactions(
        &mut self,
        network: Network,
        body_hash: &str,
        direction: &str,
    ) -> Result<Transactions> {
        self.get(
            network,
            "transactionsByMessage",
            [("body_hash", body_hash), ("direction", direction)],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    fn account(n: u8, network: Network) -> Account {
        let public_key = [n; 32];
        Account {
            name: n.to_string(),
            network,
            public_key,
            address: crate::address(public_key, network).unwrap(),
        }
    }

    #[test]
    fn batches_by_network_and_restores_vault_order() {
        let main = Network::Mainnet;
        let test = Network::Testnet;
        let index = [
            account(1, test),
            account(2, main),
            account(3, test),
            account(4, main),
        ];
        let mut requests = 0;
        let (summaries, missing) = batch_summaries(&index, |network, accounts| {
            requests += 1;
            assert_eq!(accounts.len(), 2);
            assert!(accounts.iter().all(|a| a.network == network));
            let raw = |i: usize| {
                accounts[i]
                    .address
                    .parse::<TonAddress>()
                    .unwrap()
                    .to_hex()
                    .to_uppercase()
            };
            Ok(from_value(json!({"wallets":[
                {"address":raw(1),"balance":accounts[1].name,"pq_keys_published":false},
                {"address":raw(0),"balance":accounts[0].name,"pq_keys_published":true}
            ]}))?)
        });
        assert!(missing.is_empty());
        assert_eq!(requests, 2);
        assert_eq!(
            summaries
                .iter()
                .map(|s| s.pq_keys_published)
                .collect::<Vec<_>>(),
            [Some(true), Some(true), Some(false), Some(false)]
        );
        assert_eq!(
            summaries.iter().map(|s| s.balance).collect::<Vec<_>>(),
            [Some(Gram(1)), Some(Gram(2)), Some(Gram(3)), Some(Gram(4))]
        );
    }

    #[test]
    fn failed_missing_and_duplicate_balances_are_not_zero() {
        let index: Vec<_> = (1..=101).map(|n| account(n, Network::Testnet)).collect();
        let mut sizes = vec![];
        let (summaries, missing) = batch_summaries(&index, |_, accounts| {
            sizes.push(accounts.len());
            if accounts.len() == 1 {
                return Err("offline".into());
            }
            Ok(from_value(json!({"wallets":[
                {"address":accounts[0].address,"balance":"0"},
                {"address":accounts[1].address,"balance":1},
                {"address":accounts[1].address,"balance":2},
                {"address":accounts[2].address,"balance":null}
            ]}))?)
        });
        assert_eq!(sizes, [100, 1]);
        assert_eq!(missing, (3..100).collect::<Vec<_>>());
        assert_eq!(summaries[0].balance, Some(Gram(0)));
        assert!(summaries[1..].iter().all(|s| s.balance.is_none()));
        assert!(summaries.iter().all(|s| s.pq_keys_published.is_none()));
    }

    fn success() -> Response {
        Ok(ureq::http::Response::new(
            ureq::Body::builder().data("true"),
        ))
    }

    fn keyed_client() -> Toncenter {
        Toncenter::new(|name| match name {
            "VIMMER_TONCENTER_MAINNET_API_KEY" => Some("main-key".into()),
            "VIMMER_TONCENTER_TESTNET_API_KEY" => Some("test-key".into()),
            _ => panic!("unexpected environment variable: {name}"),
        })
    }

    #[test]
    fn missing_key_does_not_borrow_the_other_networks_key() -> Result<()> {
        for (network, other) in [
            (Network::Mainnet, TESTNET_KEY),
            (Network::Testnet, MAINNET_KEY),
        ] {
            let mut rpc = Toncenter::new(|name| (name == other).then(|| "other-key".into()));
            let ok: bool = rpc.request(network, "walletStates", |_, _, key| {
                assert!(key.is_none());
                success()
            })?;
            assert!(ok);
        }
        Ok(())
    }

    #[test]
    fn key_is_sensitive_and_only_valid_values_are_sent() -> Result<()> {
        for raw in [
            None,
            Some(""),
            Some(" "),
            Some("bad\r\nvalue"),
            Some("two words"),
        ] {
            let mut rpc = Toncenter::new(|_| raw.map(Into::into));
            assert!(rpc.testnet.warning.is_some());
            let ok: bool = rpc.request(Network::Testnet, "walletStates", |_, _, key| {
                assert!(key.is_none());
                success()
            })?;
            assert!(ok && rpc.testnet.warning.is_none());
            assert!(rpc.mainnet.warning.is_some());
        }
        let mut rpc = keyed_client();
        let ok: bool = rpc.request(Network::Mainnet, "addressInformation", |agent, url, key| {
            assert_eq!(url, "https://toncenter.com/api/v3/addressInformation");
            let request = with_key(agent.get(url), key);
            let value = &request.headers_ref().unwrap()["X-API-Key"];
            assert!(value.is_sensitive());
            assert_eq!(value, "main-key");
            assert!(
                with_key(agent.post(url), key).headers_ref().unwrap()["X-API-Key"].is_sensitive()
            );
            success()
        })?;
        assert!(ok && rpc.mainnet.warning.is_none());
        let next = rpc.next;
        rpc.pace_poll(Network::Mainnet);
        assert_eq!(rpc.next - next, Duration::from_millis(1390));
        Ok(())
    }

    #[test]
    fn rejected_key_falls_back_once_and_only_for_its_network() -> Result<()> {
        for status in [401, 403] {
            let mut rpc = keyed_client();
            let mut attempts = vec![];
            let ok: bool = rpc.request(Network::Testnet, "estimateFee", |_, url, key| {
                assert_eq!(url, "https://testnet.toncenter.com/api/v3/estimateFee");
                attempts.push(key.cloned());
                if key.is_some() {
                    Err(ureq::Error::StatusCode(status))
                } else {
                    success()
                }
            })?;
            assert!(ok);
            assert_eq!(attempts, [Some(HeaderValue::from_static("test-key")), None]);
            assert!(rpc.testnet.key.is_none());
            assert_eq!(rpc.mainnet.key.unwrap(), "main-key");
        }
        Ok(())
    }

    #[test]
    fn never_rebroadcast_or_retry_unrelated_errors() {
        for (path, status) in [
            (BROADCAST, 401),
            (BROADCAST, 403),
            ("walletStates", 429),
            ("transactions", 500),
        ] {
            let mut rpc = keyed_client();
            let mut attempts = 0;
            let response: Result<bool> = rpc.request(Network::Testnet, path, |_, _, _| {
                attempts += 1;
                Err(ureq::Error::StatusCode(status))
            });
            assert_eq!(attempts, 1);
            let error = response.unwrap_err();
            assert_eq!(
                ProviderIssue::cause(error.as_ref()),
                ProviderIssue::Http(status)
            );
            assert!(!error.to_string().contains("test-key"));
            assert_eq!(rpc.testnet.key.is_some(), path != BROADCAST);
        }
    }

    #[test]
    fn rate_limit_survives_batch_and_fallback() {
        let index = [account(1, Network::Testnet)];
        let failure = || ProviderIssue::from(ureq::Error::StatusCode(429));
        let (summaries, missing) = batch_summaries(&index, |_, _| Err(failure().into()));
        assert!(missing.is_empty());
        assert_eq!(summaries[0].issue, Some(ProviderIssue::Http(429)));
        let batch = batch_summaries(&index, |_, _| Ok(WalletStates { wallets: vec![] }));
        let summary = fill_missing(&index, batch, |_| Err(failure().into()))[0];
        assert_eq!(summary.issue, Some(ProviderIssue::Http(429)));
        assert!(summary.balance.is_none());
        assert!(failure().to_string().contains("rate limit"));
    }

    #[test]
    fn omitted_wallets_use_actual_address_balances() {
        let index: Vec<_> = (1..=4).map(|n| account(n, Network::Testnet)).collect();
        let batch = batch_summaries(&index, |_, _| Ok(WalletStates { wallets: vec![] }));
        let summaries = fill_missing(&index, batch, |account| {
            let state = match account.name.as_str() {
                "1" => json!({"balance":"0", "status":"uninit"}),
                "2" => json!({"balance":"500", "status":"uninit"}),
                "3" => json!({"balance":"42", "status":"active"}),
                _ => return Err("offline".into()),
            };
            Ok(from_value(state)?)
        });
        assert_eq!(
            summaries
                .iter()
                .map(|s| (s.balance, s.pq_keys_published))
                .collect::<Vec<_>>(),
            [
                (Some(Gram(0)), Some(false)),
                (Some(Gram(500)), Some(false)),
                (Some(Gram(42)), None),
                (None, None)
            ]
        );
    }

    #[test]
    fn v3_address_information_preserves_cli_status() -> Result<()> {
        let state: State = from_value(json!({
            "balance":"0", "status":"uninit", "code":null, "data":null
        }))?;
        assert_eq!(state.status.to_string(), "uninitialized");
        assert!(!state.suspended);
        assert!(state.code.is_none() && state.data.is_none());
        assert!(from_value::<State>(json!({"error":"failure"})).is_err());
        assert!(from_value::<State>(json!({"status":"unknown","balance":"0"})).is_err());
        Ok(())
    }

    #[test]
    fn v3_requires_complete_source_fees() -> Result<()> {
        let result: EstimateResult = from_value(json!({
            "source_fees":{"in_fwd_fee":116534,"storage_fee":30396,"gas_fee":329268,"fwd_fee":66667},
            "destination_fees":[]
        }))?;
        assert_eq!(result.source_fees.total()?, Gram(542865));
        assert!(from_value::<EstimateResult>(json!({"source_fees":{}})).is_err());
        for invalid in [json!(-1), json!(1.2), json!("+42"), json!(""), json!("1e5")] {
            assert!(from_value::<Gram>(invalid).is_err());
        }
        Ok(())
    }

    #[test]
    fn exact_gram_amounts() {
        for (digits, nanos) in [
            ("0.000000001", 1),
            ("1.01", 1_010_000_000),
            ("1000000000.000000001", 1_000_000_000_000_000_001),
        ] {
            let amount = digits.parse::<Gram>().unwrap();
            assert_eq!(amount.nanograms(), nanos);
            assert_eq!(amount.to_string().parse::<Gram>().unwrap(), amount);
        }
        for s in [
            "0",
            "0.0",
            "1.",
            ".1",
            "1.0000000001",
            "-1",
            "1e3",
            "+1",
            "NaN",
            "1,000",
            "100000000000000000000000000000000",
        ] {
            assert!(s.parse::<Gram>().is_err(), "{s}");
        }
        assert!(serde_json::from_str::<State>(r#"{"status":"active"}"#).is_err());
    }
}
