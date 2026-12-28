use super::*;
use serde::Deserialize;
use ton::block_tlb::StateInit;
use ton_core::traits::tlb::TLB;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Network {
    Mainnet,
    Testnet,
}

#[derive(Clone)]
pub struct Collection {
    pub(crate) network: Network,
    pub(crate) address: TonAddress,
    pub(crate) code: TonHash,
    pub(crate) initializer: TonCell,
    pub(crate) item: TonHash,
}

impl Collection {
    // Use the trusted deployment's existing registry configuration, not release pins
    // supplied by the RPC or a second set of hashes maintained in Rust.
    pub fn from_config(json: &str) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Config {
            network: Network,
            vimmers_address: String,
            collection_code_hash: String,
            initializer: String,
            mint_code: Pins,
        }
        #[derive(Deserialize)]
        struct Pins {
            initializer: String,
            item: String,
        }
        let config: Config = serde_json::from_str(json)?;
        let initializer = TonCell::from_boc_base64(&config.initializer)?;
        ensure!(
            initializer.hash()?.to_hex() == config.mint_code.initializer,
            "wrong initializer"
        );
        Ok(Self {
            network: config.network,
            address: config.vimmers_address.parse()?,
            code: config.collection_code_hash.parse()?,
            initializer,
            item: config.mint_code.item.parse()?,
        })
    }

    pub(crate) fn identity(&self) -> String {
        let network = match self.network {
            Network::Mainnet => "mainnet",
            Network::Testnet => "testnet",
        };
        format!("{network}:{}", self.address.to_hex())
    }

    pub(crate) fn scope(&self) -> Result<String> {
        Ok(format!(
            "{}:{}:{}:{}",
            self.identity(),
            self.code,
            self.initializer.hash()?,
            self.item
        ))
    }

    pub(crate) fn item_address(&self, id: DrawingId) -> Result<TonAddress> {
        let mut identity = TonCell::builder();
        self.address.write(&mut identity)?;
        id.0.write(&mut identity)?;
        Ok(StateInit::new(self.initializer.clone(), identity.build()?).derive_address(0)?)
    }

    pub(crate) fn decode(&self, id: DrawingId, state: Account, observed: u64) -> Result<Drawing> {
        ensure!(
            state.code.hash()? == &self.item && !state.data.cell_type().is_exotic(),
            "invalid item code or data"
        );
        let mut data = state.data.parser();
        ensure!(
            TonAddress::read(&mut data)? == self.address && TonHash::read(&mut data)? == id.0,
            "wrong collection or drawing"
        );
        data.read_num::<u64>(64)?; // issuance
        let owner = TonAddress::read(&mut data)?;
        let descriptor = data.read_next_ref()?.clone();
        let tree = data.read_next_ref()?.clone();
        data.ensure_empty()?;
        let mut art = descriptor.parser();
        let size = art.read_num::<u32>(32)? as usize;
        ensure!(
            (1..=vimmer_script::BROWSER_VMA_BYTES).contains(&size)
                && TonHash::read(&mut art)? == *tree.hash()?,
            "invalid artwork descriptor"
        );
        let label = art.read_next_ref()?.clone();
        art.ensure_empty()?;
        let bits = label.data_len_bits();
        ensure!(
            !descriptor.cell_type().is_exotic()
                && !label.cell_type().is_exotic()
                && label.refs().is_empty()
                && (8..=512).contains(&bits)
                && bits.is_multiple_of(8),
            "invalid name cell"
        );
        let name = String::from_utf8(label.parser().read_bits(bits)?)?;
        ensure!(
            name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
            "invalid name"
        );
        let bytes = content(&tree, size)?;
        ensure!(
            bytes.len() == size
                && vimmer_script::drawing_id(&bytes).map_err(anyhow::Error::msg)?
                    == *id.0.as_slice_sized(),
            "drawing identity mismatch"
        );
        Ok(Drawing {
            id,
            name,
            owner,
            bytes,
            last: state.last,
            observed,
        })
    }
}

// Expand logical occurrences, not only unique cells. Apply the same
// bounds to artwork obtained from an Item and from wallet history.
pub(crate) fn content(tree: &TonCell, size: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(size.min(4096));
    let mut stack = vec![(tree, 0)];
    let mut visits = 0;
    while let Some((cell, depth)) = stack.pop() {
        visits += 1;
        let bits = cell.data_len_bits();
        ensure!(
            visits <= 8300
                && depth <= 132
                && !cell.cell_type().is_exotic()
                && bits.is_multiple_of(8)
                && bytes.len() + bits / 8 <= size,
            "invalid content tree"
        );
        if bits != 0 {
            bytes.extend(cell.parser().read_bits(bits)?);
        }
        stack.extend(cell.refs().iter().rev().map(|child| (child, depth + 1)));
    }

    Ok(bytes)
}

// Issued without registration facts is a refusal, not a mint. Item activation
// alone is not proof of registration (see contracts/nft/mint/issuance.tolk).
pub(crate) fn registration(message: &TonCell) -> Result<Option<DrawingId>> {
    let mut body = message.parser();
    if message.data_len_bits() < 32 || body.read_num::<u32>(32)? != 0x444f4e49 {
        return Ok(None);
    }
    body.read_num::<u64>(64)?;
    let id = DrawingId(TonHash::read(&mut body)?);
    let issued = body.read_bit()?;
    if issued {
        body.read_next_ref()?;
    }
    body.ensure_empty()?;
    Ok(issued.then_some(id))
}
