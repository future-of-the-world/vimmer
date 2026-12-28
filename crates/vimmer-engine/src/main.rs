use anyhow::{Result, bail};
use std::{
    env, fs, thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use vimmer_engine::{Collection, Engine, INTERVAL, Sqlite, Toncenter};

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [gallery, database] = args.as_slice() else {
        bail!(
            "Usage: vimmer-engine <trusted registry gallery bundle or config.json> <database.sqlite>\nSynchronize every five seconds. Optional: TONCENTER_API_KEY."
        );
    };
    let collection = Collection::from_gallery(&fs::read_to_string(gallery)?)?;
    let db = Sqlite::open(database, &collection)?;
    let provider = Toncenter::new(&collection, env::var("TONCENTER_API_KEY").ok())?;
    let mut engine = Engine::new(collection, provider, db);
    loop {
        let start = Instant::now();
        let observed = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        if let Err(error) = engine.tick(observed) {
            eprintln!("synchronization failed: {error:#}");
        }
        thread::sleep(INTERVAL.saturating_sub(start.elapsed()));
    }
}
