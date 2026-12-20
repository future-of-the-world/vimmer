use super::{Account, Network, Result};
use serde_json::Value;
use std::{
    fmt,
    str::FromStr,
    thread,
    time::{Duration, Instant},
};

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

    pub(crate) fn from_rpc(value: &Value) -> Result<Self> {
        if let Some(n) = value.as_u64() {
            return Ok(Self(n.into()));
        }
        let digits = value
            .as_str()
            .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
            .ok_or("invalid nanogram value from TON Center")?;
        Ok(Self(digits.parse()?))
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
        let nanos: u128 = format!("{whole}{fraction:0<9}").parse()?;
        if nanos == 0 || nanos >= 1 << 120 {
            return Err("transfer amount out of range".into());
        }
        Ok(Self(nanos))
    }
}

pub struct State {
    pub balance: Gram,
    pub status: &'static str,
    pub(crate) raw: Value,
}

impl State {
    pub(crate) fn parse(raw: Value) -> Result<Self> {
        let status = match raw["state"].as_str() {
            Some("active") => "active",
            Some("uninitialized" | "uninit") => "uninitialized",
            Some("frozen") => "frozen",
            _ => return Err("unknown TON account state".into()),
        };
        Ok(Self {
            balance: Gram::from_rpc(&raw["balance"])?,
            status,
            raw,
        })
    }
}

// Same HTTPS origins and public-tier pacing as ton/testnet-local-sign.mjs.
// No caller-supplied URLs, redirects or automatic retries of signed messages.
pub struct Toncenter {
    agent: ureq::Agent,
    next: Instant,
}

impl Default for Toncenter {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(12)))
            .build()
            .into();
        Self {
            agent,
            next: Instant::now(),
        }
    }
}

impl Toncenter {
    pub fn state(&mut self, account: &Account) -> Result<State> {
        State::parse(self.request(account, "getAddressInformation", None)?)
    }

    pub(crate) fn request(
        &mut self,
        account: &Account,
        method: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let origin = match account.network {
            Network::Mainnet => "https://toncenter.com",
            Network::Testnet => "https://testnet.toncenter.com",
        };
        let url = format!("{origin}/api/v2/{method}");
        thread::sleep(self.next.saturating_duration_since(Instant::now()));
        self.next = Instant::now() + Duration::from_millis(1500);
        let mut response = match body {
            Some(payload) => self.agent.post(&url).send_json(payload)?,
            None => {
                let mut req = self.agent.get(&url).query("address", &account.address);
                if method == "getTransactions" {
                    req = req.query("limit", "10");
                }
                req.call()?
            }
        };
        if !response.status().is_success() {
            return Err("TON Center request failed".into());
        }
        let mut envelope: Value = response
            .body_mut()
            .with_config()
            .limit(2_000_000)
            .read_json()?;
        if envelope["ok"] != true || envelope["result"].is_null() {
            return Err(format!("TON Center did not accept {method}").into());
        }
        Ok(envelope["result"].take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(State::parse(serde_json::json!({"state":"active"})).is_err());
    }
}
