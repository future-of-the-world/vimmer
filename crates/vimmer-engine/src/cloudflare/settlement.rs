//! A drawing can belong to a competing payer. Resolve only the outgoing
//! wallet message identified by the complete attempt and its later receipt.
use super::*;
use serde::Serialize;

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum State {
    Submitted,
    Minted,
    Declined,
    Drawing,
    Name,
    Refunded,
}
#[derive(Deserialize)]
struct Attempt {
    payer: String,
    id: String,
    token: String,
    controller: String,
    pricing: String,
    price: Option<String>,
}
#[derive(Deserialize)]
struct Evidence {
    handle: String,
    outcome: Option<Receipt>,
}
#[derive(Deserialize)]
struct Receipt {
    state: Kind,
    from: String,
    token: String,
    id: Option<String>,
    value: Option<String>,
}
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Minted,
    Declined,
    Refunded,
}
#[derive(Deserialize)]
struct Saved {
    state: State,
    refund: Option<String>,
    registered: u8,
    handle: String,
    receipt: Option<Kind>,
}

fn check_price(expected: Option<&str>, actual: Option<&str>) -> Result<()> {
    if let Some(price) = expected
        && let Some(value) = actual
    {
        ensure!(
            price.parse::<u128>()? == value.parse::<u128>()?,
            "Unexpected mint refund amount"
        );
    }
    Ok(())
}

async fn resolve(io: &Bindings, a: Attempt, persist: bool) -> Result<Value> {
    let key = json!([a.payer, a.token, a.id, a.controller, a.pricing]);
    let saved = if persist {
        io.query::<Saved>(
            "SELECT state,refund,registered,handle,receipt FROM mint_attempts
            WHERE payer=? AND token=? AND id=? AND controller=? AND pricing=?",
            key,
        )
        .await?
        .pop()
    } else {
        None
    };
    if let Some(row) = &saved {
        check_price(a.price.as_deref(), row.refund.as_deref())?;
        if row.state != State::Submitted {
            return Ok(json!({"state":row.state,"item":row.registered==1}));
        }
    }
    let (handle, kind) = if let Some(row) = &saved
        && row.receipt.is_some()
    {
        (row.handle.clone(), row.receipt)
    } else {
        let evidence: Option<Evidence> =
            serde_json::from_str(&io.call("evidence", Value::Null).await?)?;
        let Some(evidence) = evidence else {
            // History may be truncated or temporarily lag behind the last read.
            return Ok(if saved.is_some() {
                json!({"state":"submitted"})
            } else {
                Value::Null
            });
        };
        ensure!(reads::valid_name(&evidence.handle), "invalid payment name");
        let mut refund = None;
        let mut kind = None;
        if let Some(receipt) = evidence.outcome {
            let issuer = if receipt.state == Kind::Declined {
                &a.pricing
            } else {
                &a.controller
            };
            ensure!(
                receipt.token == a.token && receipt.from == *issuer,
                "Wrong mint receipt"
            );
            match receipt.state {
                Kind::Minted => ensure!(receipt.id.as_ref() == Some(&a.id), "Wrong minted drawing"),
                Kind::Declined => {}
                Kind::Refunded => {
                    let value = receipt.value.context("Missing refund amount")?;
                    value.parse::<u128>()?;
                    check_price(a.price.as_deref(), Some(&value))?;
                    refund = Some(value);
                }
            }
            kind = Some(receipt.state);
        }
        // Preserve the receipt before any supplementary read. A provider
        // outage or a lagging registration must not discard payment evidence.
        if persist && (saved.is_none() || kind.is_some()) {
            io.call("commit",json!([["INSERT INTO mint_attempts(payer,token,id,controller,pricing,handle,receipt,refund)
                VALUES(?,?,?,?,?,?,?,?) ON CONFLICT DO UPDATE SET receipt=excluded.receipt,refund=excluded.refund,
                observed=unixepoch() WHERE mint_attempts.receipt IS NULL AND excluded.receipt IS NOT NULL",
                [a.payer,a.token,a.id,a.controller,a.pricing,evidence.handle,kind,refund]]])).await?;
        }
        (evidence.handle, kind)
    };
    let mut state = State::Submitted;
    let mut item = Value::Null;
    if let Some(kind) = kind {
        let status = io.call("claim", Value::Null).await?.parse::<u8>()?;
        ensure!(status <= 2, "Invalid claim");
        if status == 2 {
            item = serde_json::from_str(&io.call("item", Value::Null).await?)?;
        }
        let registered = status == 2 && !item.is_null() && item != false;
        if status == 0 || registered {
            state = match kind {
                Kind::Minted => {
                    if registered {
                        State::Minted
                    } else {
                        State::Submitted
                    }
                }
                Kind::Declined => State::Declined,
                Kind::Refunded if registered => State::Drawing,
                Kind::Refunded => {
                    let name = io.call("name", json!(handle)).await?;
                    if name == "-1" || name == a.id {
                        State::Refunded
                    } else {
                        State::Name
                    }
                }
            };
        }
    }
    if state == State::Submitted {
        item = Value::Null;
    }
    if persist && state != State::Submitted {
        let registered = u8::from(!item.is_null() && item != false);
        io.call("commit",json!([["UPDATE mint_attempts SET state=?,registered=?,observed=unixepoch()
            WHERE payer=? AND token=? AND id=? AND controller=? AND pricing=? AND state='submitted' AND receipt=?",
            [state,registered,a.payer,a.token,a.id,a.controller,a.pricing,kind]]])).await?;
    }
    Ok(json!({"state":state,"item":item}))
}

#[wasm_bindgen]
pub async fn mint_outcome(
    io: Bindings,
    input: String,
    persist: bool,
) -> std::result::Result<String, JsValue> {
    let attempt = serde_json::from_str(&input).map_err(|e| error(e.into()))?;
    resolve(&io, attempt, persist)
        .await
        .map(|v| v.to_string())
        .map_err(error)
}
