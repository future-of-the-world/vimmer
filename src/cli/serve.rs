use super::{Command, Result, value};
use flate2::read::GzDecoder;
use std::{
    ffi::OsString,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read},
    net::Ipv4Addr,
    sync::OnceLock,
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

struct Asset {
    mime: &'static str,
    bytes: &'static [u8],
    compressed: bool,
    fingerprint: OnceLock<u64>,
}
macro_rules! asset {
    ($name:literal, $mime:literal) => {
        asset!($name, $mime, ".gz", true)
    };
    ($name:literal, $mime:literal, identity) => {
        asset!($name, $mime, "", false)
    };
    ($name:literal, $mime:literal, $suffix:literal, $compressed:literal) => {{
        static ASSET: Asset = Asset {
            mime: $mime,
            bytes: include_bytes!(concat!(env!("VIMMER_WEB_DIR"), "/", $name, $suffix)),
            compressed: $compressed,
            fingerprint: OnceLock::new(),
        };
        &ASSET
    }};
}

fn route(path: &str) -> Option<&'static Asset> {
    Some(include!(concat!(env!("VIMMER_WEB_DIR"), "/routes.rs")))
}

// No negotiation header: preserve the plain representation. Explicit entries override '*'.
fn choose_gzip<'a>(lines: impl Iterator<Item = &'a str>, available: bool) -> Option<bool> {
    let (mut gzip, mut identity, mut wildcard) = (None, None, None);
    for item in lines.flat_map(|s| s.split(',')) {
        let mut fields = item.split(';');
        let coding = fields.next()?.trim();
        let mut weight = 1.;
        for parameter in fields {
            if let Some((k, v)) = parameter.trim().split_once('=')
                && k.trim().eq_ignore_ascii_case("q")
            {
                weight = v
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|v| (0.0..=1.0).contains(v))
                    .unwrap_or(0.);
            }
        }
        if coding.eq_ignore_ascii_case("gzip") {
            gzip = Some(weight)
        } else if coding.eq_ignore_ascii_case("identity") {
            identity = Some(weight)
        } else if coding == "*" {
            wildcard = Some(weight)
        }
    }
    let gz = gzip.or(wildcard).unwrap_or(0.);
    let plain = identity.unwrap_or(if wildcard == Some(0.) { 0. } else { 1. });
    if available && gz > 0. && gz >= plain {
        Some(true)
    } else if plain > 0. {
        Some(false)
    } else {
        None
    }
}
fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("valid response header")
}
fn respond(req: Request) -> io::Result<()> {
    if !matches!(req.method(), Method::Get | Method::Head) {
        return req.respond(Response::empty(405).with_header(header("Allow", "GET, HEAD")));
    }
    if req.url().split('?').next() == Some("/canvas/") {
        let query = req
            .url()
            .find('?')
            .map(|i| &req.url()[i..])
            .filter(|query| query.bytes().all(|byte| byte.is_ascii_graphic()))
            .unwrap_or("");
        let location = header("Location", &format!("/canvas{query}"));
        return req.respond(Response::empty(308).with_header(location));
    }
    let path = req.url().split('?').next().unwrap_or("");
    let Some(asset) = route(path) else {
        return req.respond(Response::empty(404));
    };
    let values = |name| {
        req.headers()
            .iter()
            .filter(move |h| h.field.equiv(name))
            .map(|h| h.value.as_str())
    };
    let vary = header("Vary", "Accept-Encoding");
    let Some(gzip) = choose_gzip(values("Accept-Encoding"), asset.compressed) else {
        return req.respond(Response::empty(406).with_header(vary));
    };
    let hash = asset.fingerprint.get_or_init(|| {
        let mut h = DefaultHasher::new();
        asset.bytes.hash(&mut h);
        h.finish()
    });
    let tag = format!("\"{hash:x}-{}\"", if gzip { "gzip" } else { "identity" });
    let cache = header(
        "Cache-Control",
        if path.starts_with("/_immutable/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        },
    );
    let etag = header("ETag", &tag);
    if values("If-None-Match")
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .any(|v| v == "*" || v.strip_prefix("W/").unwrap_or(v) == tag)
    {
        return req.respond(
            Response::empty(304)
                .with_header(cache)
                .with_header(etag)
                .with_header(vary),
        );
    }
    let mut headers = vec![header("Content-Type", asset.mime), vary, cache, etag];
    let (body, len): (Box<dyn Read>, usize) = if gzip {
        headers.push(header("Content-Encoding", "gzip"));
        (Box::new(asset.bytes), asset.bytes.len())
    } else if !asset.compressed {
        (Box::new(asset.bytes), asset.bytes.len())
    } else {
        // Single-member gzip files from build.rs; all assets fit in 32 bits.
        let trailer = asset.bytes.last_chunk::<4>().expect("gzip trailer");
        (
            Box::new(GzDecoder::new(asset.bytes)),
            u32::from_le_bytes(*trailer) as usize,
        )
    };
    req.respond(
        Response::new(StatusCode(200), headers, body, Some(len), None)
            .with_chunked_threshold(usize::MAX),
    )
}
pub(super) fn run(args: &[OsString]) -> Result<()> {
    let mut bind = Ipv4Addr::LOCALHOST;
    let mut port = 8000u16;
    let mut i = 0;
    while i < args.len() {
        match args[i].to_str() {
            Some("--bind") => {
                bind = value(Command::Serve, args, &mut i, "--bind")?
                    .parse()
                    .map_err(|_| Command::Serve.usage_error("--bind requires an IPv4 address"))?;
            }
            Some("--port") => {
                port = value(Command::Serve, args, &mut i, "--port")?
                    .parse()
                    .map_err(|_| {
                        Command::Serve.usage_error("--port requires an integer from 0 to 65535")
                    })?;
            }
            _ => {
                return Err(Command::Serve.usage_error(format_args!(
                    "unknown option: {}",
                    args[i].to_string_lossy()
                )));
            }
        }
        i += 1
    }
    let server = Server::http((bind, port)).map_err(|e| {
        let action = if e
            .downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::AddrInUse)
        {
            "Choose a different port or use `vimmer serve --port 0` for a free port."
        } else {
            "Check the local address and port with `vimmer serve --help`."
        };
        format!("Cannot start the web server at {bind}:{port}.\n\nReason:  {e}\n\n{action}")
    })?;
    println!("Vimmer: http://{}/", server.server_addr());
    for req in server.incoming_requests() {
        if let Err(e) = respond(req) {
            eprintln!("Warning: Could not send web response: {e}")
        }
    }
    Ok(())
}
