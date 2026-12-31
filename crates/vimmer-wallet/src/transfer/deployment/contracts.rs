use super::*;
use std::collections::HashMap;
use ton::block_tlb::{SimpleLib, StateInit};
use ton_core::types::tlb_core::TLBEitherRef;

// Release-pinned cells compiled into the binary by build.rs. Nothing is
// downloaded or trusted from an RPC: a deployment and an upgrade both use these.
#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(in crate::transfer) struct Bundle {
    cells: HashMap<String, String>,
    pub(in crate::transfer) geometry_validators: Vec<String>,
}

pub(in crate::transfer) fn bundle() -> Result<Bundle> {
    Ok(serde_json::from_str(include_str!(concat!(
        env!("OUT_DIR"),
        "/mint-contracts.json"
    )))?)
}

pub(in crate::transfer) fn cell(bundle: &Bundle, key: &str) -> Result<TonCell> {
    let boc = bundle
        .cells
        .get(key)
        .ok_or("deployment unavailable: run npm ci --prefix ton and rebuild Vimmer")?;
    Ok(TonCell::from_boc_base64(boc)?)
}

// A fresh primary: release, job sequence, no active or reserved work, the admin
// as authority, slot 0, and the worker earmark of 0.25 GRAM inside the balance.
pub(in crate::transfer) fn validator_data(admin: TonAddress, sequence: u64) -> Result<TonCell> {
    let mut v = TonCell::builder();
    v.write_num(&1u32, 32)?; // Validator release
    v.write_num(&sequence, 64)?;
    v.write_num(&0u32, 8 + 16 + 1)?;
    admin.to_msg_address_int().write(&mut v)?;
    v.write_num(&0u16, 16)?;
    TLBCoins::from_num(&250_000_000u128)?.write(&mut v)?;
    v.write_num(&0u8, 3)?;
    Ok(v.build()?)
}

pub(in crate::transfer) struct Target {
    pub role: &'static str,
    pub address: TonAddress,
    pub amount: Gram,
    pub init: StateInit,
}

impl Target {
    pub(in crate::transfer) fn new(
        role: &'static str,
        code: TonCell,
        data: TonCell,
        legacy_salt: Option<&TonCell>,
        amount: u128,
    ) -> Result<Self> {
        let mut init = StateInit::new(code, data);
        // Only reconstruct old addresses to verify a saved submission.
        if let Some(salt) = legacy_salt {
            init.library.insert(
                *salt.hash()?,
                SimpleLib {
                    public: false,
                    root: salt.clone().into(),
                },
            );
        }
        Ok(Self {
            role,
            address: init.derive_address(0)?,
            amount: Gram(amount),
            init,
        })
    }

    pub fn message(&self) -> Result<TonCell> {
        let mut info = CommonMsgInfoInt::new(
            self.address.to_msg_address(),
            TLBCoins::from_num(&self.amount.0)?,
        );
        info.bounce = false;
        let mut msg = Msg::new(info, TonCell::empty().clone());
        msg.init = Some(TLBEitherRef::new_with_layout(
            self.init.clone(),
            EitherRefLayout::ToRef,
        ));
        msg.body.layout = EitherRefLayout::ToCell;
        Ok(msg.to_cell()?)
    }
}

pub(super) struct MintContracts {
    pub targets: [Target; 4],
    pub authorized: TonHash,
}

impl MintContracts {
    pub fn collection(&self) -> &Target {
        &self.targets[2]
    }
    pub fn controller(&self) -> &Target {
        &self.targets[3]
    }

    pub fn authorize(&self) -> Result<TonCell> {
        let mut body = TonCell::builder();
        body.write_num(&0x4354524cu32, 32)?;
        self.controller()
            .address
            .to_msg_address_int()
            .write(&mut body)?;
        let mut info = CommonMsgInfoInt::new(
            self.collection().address.to_msg_address(),
            TLBCoins::from_num(&ALLOWANCE.0)?,
        );
        info.bounce = true;
        Ok(Msg::new(info, body.build()?).to_cell()?)
    }

    pub fn build(
        admin: TonAddress,
        treasury: TonAddress,
        price: Gram,
        id: [u8; 16],
        legacy: bool,
    ) -> Result<Self> {
        let bundle = bundle()?;
        let mut salt = TonCell::builder();
        salt.write_bits(id, 128)?;
        let salt = salt.build()?;
        let legacy_salt = legacy.then_some(&salt);
        // Seed existing monotonic identifiers, leaving at least 2^63 increments
        // before overflow. No code hashes or serialized data layouts change.
        let seed = |bytes: [u8; 8]| {
            if legacy {
                0
            } else {
                u64::from_be_bytes(bytes) >> 1
            }
        };
        let sequence = seed(id[..8].try_into()?);
        let policy = seed(id[8..].try_into()?) + 1;
        let validator = Target::new(
            "Validator",
            cell(&bundle, "validator")?,
            validator_data(admin, sequence)?,
            legacy_salt,
            350_000_000,
        )?;

        let mut p = TonCell::builder();
        admin.to_msg_address_int().write(&mut p)?;
        treasury.to_msg_address_int().write(&mut p)?;
        p.write_num(&policy, 64)?;
        TLBCoins::from_num(&price.0)?.write(&mut p)?;
        p.write_bit(false)?;
        p.write_ref(cell(&bundle, "funding")?)?;
        p.write_num(&0u64, 2 + 32)?;
        p.write_ref(cell(&bundle, "targets")?)?;
        let pricing = Target::new(
            "Pricing",
            cell(&bundle, "pricing")?,
            p.build()?,
            legacy_salt,
            100_000_000,
        )?;

        let registry = |epoch: u64, issuer: TonAddress| -> Result<TonCell> {
            let mut settings = TonCell::builder();
            admin.to_msg_address_int().write(&mut settings)?;
            settings.write_num(&0u8, 2)?;
            issuer.to_msg_address_int().write(&mut settings)?;
            for key in ["item", "prefix", "extension", "routing"] {
                settings.write_ref(cell(&bundle, key)?)?;
            }
            let mut root = TonCell::builder();
            root.write_num(&epoch, 64)?;
            root.write_bit(false)?;
            root.write_ref(settings.build()?)?;
            root.write_num(&sequence, 64)?;
            root.write_num(&0u64, 8 + 16 + 1 + 1 + 2 + 32)?;
            Ok(root.build()?)
        };
        let code = cell(&bundle, "collection")?;
        if code.hash()?.to_hex() != crate::collection::COLLECTION_HASH {
            return Err("unsupported Collection code hash".into());
        }
        let collection = Target::new(
            "Collection",
            code,
            registry(0, TonAddress::ZERO)?,
            legacy_salt,
            400_000_000,
        )?;
        let mut terms = TonCell::builder();
        for address in [admin, pricing.address, validator.address] {
            address.to_msg_address_int().write(&mut terms)?;
        }
        terms.write_num(&1u64, 64)?;
        let mut c = TonCell::builder();
        collection.address.to_msg_address_int().write(&mut c)?;
        c.write_ref(terms.build()?)?;
        c.write_num(&0u128, 64 + 4 + 1 + 1 + 2 + 1 + 32 + 4 + 1)?;
        let controller = Target::new(
            "Controller",
            cell(&bundle, "controller")?,
            c.build()?,
            legacy_salt,
            250_000_000,
        )?;
        let authorized = *registry(1, controller.address)?.hash()?;
        Ok(Self {
            targets: [validator, pricing, collection, controller],
            authorized,
        })
    }
}
