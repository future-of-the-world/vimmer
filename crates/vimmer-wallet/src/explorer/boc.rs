//! v3 exposes indexed transaction fields and message cells, not a transaction
//! BoC. Re-encode ordinary transactions only if every cell hash matches.
use super::{Message, Record, TxView};
use crate::{Gram, Result};
use serde::de::DeserializeOwned;
use serde_json::Value;
use ton::block_tlb::*;
use ton_core::{cell::TonCell, traits::tlb::TLB, types::tlb_core::*};

fn field<T: DeserializeOwned>(v: &Value, key: &str) -> Result<T> {
    T::deserialize(&v[key])
        .map_err(|_| format!("missing or invalid transaction field: {key}").into())
}
fn number<T: std::str::FromStr>(v: &Value, key: &str) -> Result<T> {
    let value = &v[key];
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
        .parse()
        .map_err(|_| format!("invalid numeric transaction field: {key}").into())
}
fn coins(v: &Value, key: &str) -> Result<TLBCoins> {
    Ok(TLBCoins::new(field::<Gram>(v, key)?.nanograms()))
}
fn optional<T>(v: &Value, parse: impl FnOnce(&Value) -> Result<T>) -> Result<Option<T>> {
    if v.is_null() {
        Ok(None)
    } else {
        parse(v).map(Some)
    }
}
fn fee(v: &Value, key: &str) -> Result<Option<TLBCoins>> {
    optional(&v[key], |_| coins(v, key))
}
fn var<const N: usize>(value: u64) -> VarLenBytes<u64, N> {
    VarLenBytes::new(value, (64 - value.leading_zeros() as usize).div_ceil(8) * 8)
}
fn size(v: &Value) -> Result<StorageUsedShort> {
    Ok(StorageUsedShort {
        cells: var(number(v, "cells")?),
        bits: var(number(v, "bits")?),
    })
}
fn status(v: &str) -> Result<AccountStatus> {
    Ok(match v {
        "active" => AccountStatusActive.into(),
        "uninit" => AccountStatusUninit.into(),
        "nonexist" => AccountStatusNotExist.into(),
        "frozen" => AccountStatusFrozen.into(),
        _ => return Err("unknown TON account status".into()),
    })
}
fn change(v: &Value) -> Result<AccStatusChange> {
    Ok(match v["status_change"].as_str() {
        Some("unchanged") => AccStatusChangeUnchanged.into(),
        Some("frozen") => AccStatusChangeFrozen.into(),
        Some("deleted") => AccStatusChangeDeleted.into(),
        _ => return Err("unknown TON status change".into()),
    })
}

fn message(m: &Message, v: &Value) -> Result<Msg> {
    let info = match (m.source, m.destination) {
        (None, Some(dst)) => CommonMsgInfo::ExtIn(CommonMsgInfoExtIn {
            src: MsgAddressExt::NONE,
            dst: dst.to_msg_address_int(),
            import_fee: coins(v, "import_fee")?,
        }),
        (Some(src), Some(dst)) => CommonMsgInfo::Int(CommonMsgInfoInt {
            ihr_disabled: field(v, "ihr_disabled")?,
            bounce: field(v, "bounce")?,
            bounced: field(v, "bounced")?,
            src: src.to_msg_address(),
            dst: dst.to_msg_address(),
            value: CurrencyCollection::new(coins(v, "value")?),
            ihr_fee: match fee(v, "extra_flags")? {
                Some(flags) => flags,
                None => coins(v, "ihr_fee")?,
            },
            fwd_fee: coins(v, "fwd_fee")?,
            created_lt: number(v, "created_lt")?,
            created_at: number(v, "created_at")?,
        }),
        (Some(src), None) => CommonMsgInfo::ExtOut(CommonMsgInfoExtOut {
            src: src.to_msg_address_int(),
            dst: MsgAddressExt::NONE,
            created_lt: number(v, "created_lt")?,
            created_at: number(v, "created_at")?,
        }),
        _ => return Err("unsupported message addressing".into()),
    };
    let body = m
        .message_content
        .as_ref()
        .ok_or("missing message body")?
        .cell()?;
    let mut msg = Msg::new(info, body);
    msg.init = optional(&v["init_state"], |s| {
        Ok(TLBEitherRef::new(StateInit::from_boc_base64(
            s["body"].as_str().ok_or("missing state init")?,
        )?))
    })?;
    // The index omits the original inline/reference choices for init and body.
    for init in [EitherRefLayout::ToCell, EitherRefLayout::ToRef] {
        if let Some(cell) = msg.init.as_mut() {
            cell.layout = init;
        }
        for layout in [EitherRefLayout::ToCell, EitherRefLayout::ToRef] {
            msg.body.layout = layout;
            if msg.cell_hash().is_ok_and(|h| h == m.hash) {
                return Ok(msg);
            }
        }
    }
    Err("cannot reproduce the indexed message hash".into())
}

fn compute(v: &Value) -> Result<TrComputePhase> {
    if field::<bool>(v, "skipped")? {
        let reason = match v["reason"].as_str() {
            Some("no_state") => TxComputeSkipReasonNoState.into(),
            Some("bad_state") => TxComputeSkipReasonBadState.into(),
            Some("no_gas") => TxComputeSkipReasonNoGas.into(),
            Some("suspended") => TxComputeSkipReasonSuspended.into(),
            _ => return Err("unsupported compute skip reason".into()),
        };
        return Ok(TrComputePhaseSkipped { reason }.into());
    }
    Ok(TrComputePhase::VM(Box::new(TrComputePhaseVM {
        success: field(v, "success")?,
        msg_state_used: field(v, "msg_state_used")?,
        account_activated: field(v, "account_activated")?,
        gas_fees: coins(v, "gas_fees")?,
        compute_phase_vm_info: TLBRef::new(ComputePhaseVMInfo {
            gas_used: var(number(v, "gas_used")?),
            gas_limit: var(number(v, "gas_limit")?),
            gas_credit: optional(&v["gas_credit"], |_| Ok(var(number(v, "gas_credit")?)))?,
            mode: field(v, "mode")?,
            exit_code: field(v, "exit_code")?,
            exit_arg: field(v, "exit_arg")?,
            vm_steps: field(v, "vm_steps")?,
            vm_init_state_hash: field(v, "vm_init_state_hash")?,
            vm_final_state_hash: field(v, "vm_final_state_hash")?,
        }),
    })))
}

fn description(v: &Value) -> Result<TxDescr> {
    if v["type"] != "ord" {
        return Err("BoC export requires an ordinary transaction".into());
    }
    Ok(TxDescr::Ord(TxDescrOrd {
        credit_first: field(v, "credit_first")?,
        storage_phase: optional(&v["storage_ph"], |s| {
            Ok(TrStoragePhase {
                storage_fees_collected: coins(s, "storage_fees_collected")?,
                storage_fees_due: fee(s, "storage_fees_due")?,
                status_change: change(s)?,
            })
        })?,
        credit_phase: optional(&v["credit_ph"], |c| {
            Ok(TrCreditPhase {
                due_fees_collected: fee(c, "due_fees_collected")?,
                credit: CurrencyCollection::new(coins(c, "credit")?),
            })
        })?,
        compute_phase: compute(&v["compute_ph"])?,
        action: optional(&v["action"], |a| {
            Ok(TLBRef::new(TrActionPhase {
                success: field(a, "success")?,
                valid: field(a, "valid")?,
                no_funds: field(a, "no_funds")?,
                status_change: change(a)?,
                total_fwd_fees: fee(a, "total_fwd_fees")?,
                total_action_fees: fee(a, "total_action_fees")?,
                result_code: field(a, "result_code")?,
                result_arg: field(a, "result_arg")?,
                tot_actions: field(a, "tot_actions")?,
                spec_actions: field(a, "spec_actions")?,
                skipped_actions: field(a, "skipped_actions")?,
                msgs_created: field(a, "msgs_created")?,
                action_list_hash: field(a, "action_list_hash")?,
                tot_msg_size: size(&a["tot_msg_size"])?,
            }))
        })?,
        aborted: field(v, "aborted")?,
        destroyed: field(v, "destroyed")?,
        bounce: optional(&v["bounce"], |b| {
            Ok(match b["type"].as_str() {
                Some("negfunds") => TrBouncePhaseNegFunds.into(),
                Some("nofunds") => TrBouncePhaseNoFunds {
                    msg_size: size(&b["msg_size"])?,
                    req_fwd_fee: coins(b, "req_fwd_fee")?,
                }
                .into(),
                Some("ok") => TrBouncePhaseOk {
                    msg_size: size(&b["msg_size"])?,
                    msg_fees: coins(b, "msg_fees")?,
                    fws_fees: coins(b, "fwd_fees")?,
                }
                .into(),
                _ => return Err("unsupported bounce phase".into()),
            })
        })?,
    }))
}

impl Record<TxView> {
    pub fn boc(&self) -> Result<Vec<u8>> {
        let v = &self.raw;
        let t = &self.data;
        let msgs = TxMsgs {
            in_msg: t
                .in_msg
                .as_ref()
                .map(|m| message(m, &v["in_msg"]))
                .transpose()?,
            out_msgs: t
                .out_msgs
                .iter()
                .enumerate()
                .map(|(i, m)| message(m, &v["out_msgs"][i]))
                .collect::<Result<_>>()?,
        };
        let tx = Tx {
            account_addr: t.account.hash,
            lt: t.lt.parse()?,
            prev_tx_hash: field(v, "prev_trans_hash")?,
            prev_tx_lt: number(v, "prev_trans_lt")?,
            now: t.now,
            out_msgs_cnt: t.out_msgs.len().try_into()?,
            orig_status: status(&t.orig_status)?,
            end_status: status(&t.end_status)?,
            msgs: TLBRef::new(msgs),
            total_fees: CurrencyCollection::new(TLBCoins::new(t.total_fees.nanograms())),
            state_update: TLBRef::new(HashUpdate {
                old: field(&v["account_state_before"], "hash")?,
                new: field(&v["account_state_after"], "hash")?,
            }),
            descr: TLBRef::new(description(&v["description"])?),
        };
        let cell: TonCell = tx.to_cell()?;
        if cell.hash()? != &t.hash {
            return Err(
                "indexed fields do not reproduce the transaction hash; no BoC exported".into(),
            );
        }
        Ok(cell.to_boc_extra(true)?)
    }
}
