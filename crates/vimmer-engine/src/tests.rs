use super::*;
use ton_core::traits::tlb::TLB;

fn address(n: u8) -> TonAddress {
    TonAddress::new(0, [n; 32].into())
}
fn cursor(n: u8) -> Cursor {
    Cursor {
        lt: n.into(),
        hash: [n; 32].into(),
    }
}
fn cell(bytes: &[u8]) -> TonCell {
    let mut b = TonCell::builder();
    b.write_bits(bytes, 8 * bytes.len()).unwrap();
    b.build().unwrap()
}
fn collection() -> Collection {
    Collection {
        network: collection::Network::Testnet,
        directory: None,
        address: address(1),
        initializer: cell(&[2]),
        code: *cell(&[3]).hash().unwrap(),
        item: *cell(&[4]).hash().unwrap(),
    }
}
fn dots(n: u8) -> Vec<u8> {
    let mut bytes = b"VMA\x01\xe0".to_vec();
    bytes.resize(5 + n as usize, 0);
    bytes
}
fn id(n: u8) -> DrawingId {
    DrawingId(vimmer_script::drawing_id(&dots(n)).unwrap().into())
}
fn issued(n: u8, success: bool) -> Result<TonCell> {
    let mut msg = TonCell::builder();
    msg.write_num(&0x444f4e49u32, 32)?;
    msg.write_num(&1u64, 64)?;
    id(n).0.write(&mut msg)?;
    msg.write_bit(success)?;
    if success {
        msg.write_ref(cell(&[1]))?;
    }
    Ok(msg.build()?)
}
fn item(n: u8, owner: u8, lt: u8) -> Result<Account> {
    let bytes = dots(n);
    let tree = cell(&bytes);
    let mut art = TonCell::builder();
    art.write_ref(cell(format!("Dots_{n}").as_bytes()))?;
    art.write_num(&(bytes.len() as u32), 32)?;
    tree.hash()?.write(&mut art)?;
    let mut data = TonCell::builder();
    collection().address.write(&mut data)?;
    id(n).0.write(&mut data)?;
    data.write_num(&1u64, 64)?;
    address(owner).write(&mut data)?;
    data.write_ref(art.build()?)?;
    data.write_ref(tree)?;
    Ok(Account {
        address: collection().item_address(id(n))?,
        last: cursor(lt),
        code: cell(&[4]),
        data: data.build()?,
    })
}

#[derive(Default)]
struct Source {
    head: u8,
    page: Vec<Transaction>,
    items: Vec<Account>,
    calls: Vec<Vec<TonAddress>>,
    history_calls: usize,
}
impl Provider for Source {
    async fn fingerprints(&mut self, addresses: &[TonAddress]) -> Result<Vec<Fingerprint>> {
        self.calls.push(addresses.to_vec());
        let mut states = vec![Fingerprint {
            address: collection().address,
            code: collection().code,
            data: *cell(&[]).hash()?,
            last: cursor(self.head),
        }];
        for row in &self.items {
            states.push(Fingerprint {
                address: row.address,
                last: row.last,
                code: *row.code.hash()?,
                data: *row.data.hash()?,
            });
        }
        Ok(states)
    }
    async fn accounts(&mut self, addresses: &[TonAddress]) -> Result<Vec<Account>> {
        let mut rows = std::mem::take(&mut self.items);
        rows.push(Account {
            address: collection().address,
            code: cell(&[3]),
            data: cell(&[]),
            last: cursor(self.head),
        });
        rows.retain(|r| addresses.contains(&r.address));
        Ok(rows)
    }
    async fn history(&mut self, _: TonAddress, _: Cursor) -> Result<Vec<Transaction>> {
        self.history_calls += 1;
        Ok(std::mem::take(&mut self.page))
    }
}
impl Source {
    fn advance(&mut self, messages: Vec<TonCell>) {
        let previous = cursor(self.head);
        self.head += 1;
        self.page.push(Transaction {
            accepted: None,
            previous,
            current: cursor(self.head),
            messages,
        });
    }
}
fn engine() -> Result<Engine<Source, Sqlite>> {
    Ok(Engine::new(
        collection(),
        Source::default(),
        Sqlite::open(":memory:", &collection())?,
    ))
}

#[test]
fn one_batch_for_hints_and_rotation_no_provider_on_reads() -> Result<()> {
    let mut e = engine()?;
    e.provider
        .advance(vec![issued(0, true)?, issued(0, true)?, issued(1, false)?]);
    e.tick(5)?;
    assert_eq!(e.reader().status()?.pending, 1);
    assert!(matches!(e.reader().drawing(id(1))?, Lookup::Unknown));
    for _ in 0..100 {
        e.newly_minted(id(0))?;
        e.newly_minted(id(1))?;
    }
    e.provider.advance(vec![issued(1, true)?]);
    e.provider.items = vec![item(1, 6, 1)?, item(0, 5, 1)?];
    e.tick(10)?;
    assert_eq!(e.provider.calls[1].len(), 3);
    assert_eq!(e.reader().status()?.drawings, 2);
    for _ in 0..100 {
        assert!(matches!(
            e.reader().drawing(id(1))?,
            Lookup::Available { stale: false, .. }
        ));
        assert_eq!(e.reader().status()?.synced, cursor(2));
    }
    assert_eq!(e.provider.calls.len(), 2);
    e.tick(15)?;
    assert_eq!(e.provider.calls.len(), 3);
    assert_eq!(e.provider.history_calls, 2);
    assert_eq!(e.reader().status()?.stale, 2);
    Ok(())
}

#[test]
fn hints_do_not_prove_registration_and_expire() -> Result<()> {
    let mut e = engine()?;
    e.newly_minted(id(0))?;
    e.provider.items = vec![item(0, 5, 1)?];
    e.tick(5)?;
    assert!(matches!(e.reader().drawing(id(0))?, Lookup::Pending));
    for i in 2..=12 {
        e.tick(i * 5)?;
    }
    assert!(matches!(e.reader().drawing(id(0))?, Lookup::Unknown));
    Ok(())
}

#[test]
fn transfers_cannot_be_reversed_by_stale_or_invalid_data() -> Result<()> {
    let mut e = engine()?;
    e.newly_minted(id(0))?;
    e.provider.advance(vec![issued(0, true)?]);
    for (time, owner, lt) in [(5, 5, 1), (10, 6, 2), (15, 5, 1), (20, 5, 2)] {
        e.provider.items = vec![item(0, owner, lt)?];
        e.tick(time)?;
    }
    let mut bad = item(0, 7, 3)?;
    bad.code = cell(&[5]);
    e.provider.items = vec![bad];
    e.tick(25)?;
    let Lookup::Available { drawing, stale } = e.reader().drawing(id(0))? else {
        panic!("lost valid state")
    };
    assert!(stale);
    assert_eq!(drawing.owner, address(6));
    assert_eq!(drawing.bytes, dots(0));
    assert_eq!(drawing.observed, 10);
    Ok(())
}

#[test]
fn gaps_and_conflicting_heads_never_publish() -> Result<()> {
    let mut e = engine()?;
    e.provider.advance(vec![issued(0, true)?]);
    e.provider.advance(vec![issued(1, true)?]);
    e.provider.page[1].previous.hash = TonHash::ZERO;
    assert!(e.tick(5).is_err());
    assert_eq!(e.reader().status()?.observed, None);
    assert_eq!(e.reader().status()?.pending, 0);
    e.provider.head = 0;
    e.provider.advance(vec![issued(0, true)?]);
    e.provider.page[0].current.hash = TonHash::ZERO;
    assert!(e.tick(10).is_err());
    assert_eq!(e.reader().status()?.synced, Cursor::default());
    Ok(())
}

#[test]
fn bounded_rotation_and_checkpoint_survive_restart() -> Result<()> {
    let file = tempfile::NamedTempFile::new()?;
    let open = || Sqlite::open(file.path(), &collection());
    let mut e = Engine::new(collection(), Source::default(), open()?);
    e.provider
        .advance((0..60).map(|n| issued(n, true)).collect::<Result<_>>()?);
    e.tick(5)?;
    drop(e);
    assert!(
        Sqlite::open(
            file.path(),
            &Collection {
                address: address(8),
                ..collection()
            }
        )
        .is_err()
    );
    let mut e = Engine::new(
        collection(),
        Source {
            head: 1,
            ..Default::default()
        },
        open()?,
    );
    e.tick(10)?;
    e.tick(15)?;
    assert_eq!(e.provider.history_calls, 0);
    assert_eq!(e.provider.calls[0].len(), 50);
    assert_eq!(
        e.provider
            .calls
            .iter()
            .flatten()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        61
    );
    Ok(())
}
