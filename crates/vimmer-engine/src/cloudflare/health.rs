//! Rent is accrued over the intersection with every price interval, then
//! rounded once, just like the TVM. Wire amounts remain decimal strings.
use super::*;
use ton::block_tlb::ShardAccount;
use ton_core::{traits::tlb::TLB, types::tlb_core::TLBCoins};

#[derive(Deserialize)]
struct Price {
    since: u32,
    bit: String,
    cell: String,
}

fn amount(info: &Value, key: &str) -> Result<u128> {
    Ok(info[key].as_str().context("missing amount")?.parse()?)
}

fn price(mut info: Value, schedule: &[Price], now: u32) -> Result<Value> {
    let paid = u32::try_from(info["lastPaid"].as_u64().context("missing rent time")?)?;
    ensure!(
        paid > 0 && paid <= now && schedule.first().is_some_and(|p| p.since <= paid),
        "Incomplete storage history"
    );
    let bits = amount(&info, "bits")?;
    let cells = amount(&info, "cells")?;
    let (mut rent, mut rate) = (0u128, 0u128);
    for (i, p) in schedule
        .iter()
        .enumerate()
        .take_while(|(_, p)| p.since <= now)
    {
        let end = schedule.get(i + 1).map_or(now, |p| p.since.min(now));
        let duration = end.saturating_sub(paid.max(p.since));
        rate = bits
            .checked_mul(p.bit.parse()?)
            .and_then(|b| cells.checked_mul(p.cell.parse().ok()?)?.checked_add(b))
            .context("invalid rent rate")?;
        rent = rent
            .checked_add(rate.checked_mul(duration.into()).context("rent overflow")?)
            .context("rent overflow")?;
    }
    let annual = rate
        .checked_mul(31_536_000)
        .context("annual rent overflow")?
        .div_ceil(65536);
    let accrued = rent.div_ceil(65536);
    let balance = amount(&info, "balanceNano")?;
    let mut due = amount(&info, "dueNano")?
        .checked_add(accrued)
        .context("fee overflow")?;
    for key in ["escrowNano", "recoveryNano", "cleanupNano"] {
        if !info[key].is_null() {
            due = due
                .checked_add(amount(&info, key)?)
                .context("reserve overflow")?;
        }
    }
    if !info["workerEarmarkNano"].is_null() {
        let backed = amount(&info, "workerEarmarkNano")?
            .min(balance.saturating_sub(due).saturating_sub(40_000_000));
        info["workerPoolNano"] = json!(backed.to_string());
        due += backed;
    }
    let available = balance.saturating_sub(due);
    info["accruedNano"] = json!(accrued.to_string());
    info["annualRentNano"] = json!(annual.to_string());
    info["availableNano"] = json!(available.to_string());
    info["shortfallNano"] = json!(due.saturating_sub(balance).to_string());
    info["coverageYears"] = json!(
        (available * 100)
            .checked_div(annual)
            .map(|n| n as f64 / 100.0)
    );
    Ok(info)
}

fn measure(input: Value) -> Result<Value> {
    let schedule: Vec<Price> = serde_json::from_value(input["schedule"].clone())?;
    let now = input["now"]
        .as_u64()
        .context("missing observation time")?
        .try_into()?;
    if !input["info"].is_null() {
        return price(input["info"].clone(), &schedule, now);
    }
    let root = TonCell::from_boc_base64(input["cell"].as_str().context("missing shard cell")?)?;
    ensure!(
        !root.cell_type().is_exotic()
            && root
                .refs()
                .first()
                .is_some_and(|cell| !cell.cell_type().is_exotic()),
        "Invalid basechain account"
    );
    let shard = ShardAccount::from_cell(&root)?;
    let Some(account) = shard.account.as_account() else {
        return Ok(json!({"status":"missing"}));
    };
    let address = TonAddress::try_from(account.addr.clone())?;
    ensure!(
        address.workchain == 0 && input["address"] == address.to_hex(),
        "Unexpected monitoring account"
    );
    let balance = account.storage.balance.coins.to_u128().to_string();
    if shard.account.as_active().is_none() {
        return Ok(
            json!({"status":if shard.account.as_frozen().is_some(){"frozen"}else{"uninit"},"balanceNano":balance}),
        );
    }
    let code = shard
        .account
        .get_code()
        .context("missing code")?
        .hash()?
        .to_hex();
    let state = shard.account.get_data().context("missing data")?;
    let stats = &account.storage_stat;
    let mut out = json!({"status":"active","hash":code,"balanceNano":balance,"lastPaid":stats.last_paid,
        "lastTransactionLt":shard.last_tx_lt.to_string(),"lastHash":shard.last_tx_hash.to_hex(),
        "bits":stats.used.bits.data.to_string(),"cells":stats.used.cells.data.to_string(),
        "dueNano":stats.due_payment.map_or(0,|v|v.to_u128()).to_string()});
    let mut data = state.parser();
    match input["role"].as_str() {
        Some("controller") => {
            TonAddress::read(&mut data)?;
            data.seek_bits(64)?;
            out["escrowNano"] = json!(TLBCoins::read(&mut data)?.to_u128().to_string());
            data.seek_bits(2)?;
            TonAddress::read(&mut data)?;
            data.seek_bits(33)?;
            out["recoveryNano"] = json!(TLBCoins::read(&mut data)?.to_u128().to_string());
        }
        Some("validator") => {
            data.seek_bits(96)?;
            let active = data.read_num::<u8>(8)?;
            out["active"] = json!(active);
            out["reservedCells"] = json!(data.read_num::<u16>(16)?);
            data.read_bit()?;
            let parent = TonAddress::read(&mut data)?;
            let slot = data.read_num::<u8>(8)?;
            let worker = &input["worker"];
            if !worker.is_null() {
                ensure!(
                    worker["slot"] == slot
                        && worker["parent"] == parent.to_hex()
                        && worker["hash"] == code,
                    "Unexpected Validator worker"
                );
            }
            data.seek_bits(8)?;
            out["slot"] = json!(slot);
            out["workerEarmarkNano"] = json!(TLBCoins::read(&mut data)?.to_u128().to_string());
            out["cleanupNano"] = json!((u64::from(active) * 20_000_000).to_string());
        }
        Some("collection" | "pricing") => {}
        _ => anyhow::bail!("invalid service role"),
    }
    if input["details"] == true {
        out["data"] = json!(state.to_boc_base64()?);
    }
    price(out, &schedule, now)
}

#[wasm_bindgen]
pub fn account_health(input: &str) -> std::result::Result<String, JsValue> {
    measure(serde_json::from_str(input).map_err(|e| error(e.into()))?)
        .map(|v| v.to_string())
        .map_err(error)
}
