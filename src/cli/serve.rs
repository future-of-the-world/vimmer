use super::{Result, value};
use flate2::read::GzDecoder;
use std::{
    ffi::OsString,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read},
    net::Ipv4Addr,
    sync::OnceLock,
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

pub(super) const HELP: &str = "vimmer serve [--bind ADDRESS] [--port PORT]\nServe the embedded web app until Ctrl-C, without opening a browser. No asset directory required.\n--bind ADDRESS   IPv4 listening address (default 127.0.0.1).\n--port PORT      TCP port 0..65535 (default 8000); 0 selects a free port.\nExample: vimmer serve --bind 0.0.0.0 --port 8080 (use the computer's LAN IP in the browser)";
struct Asset {
    mime: &'static str,
    gzip: &'static [u8],
    fingerprint: OnceLock<u64>,
}
macro_rules! asset {
    ($name:literal,$mime:literal) => {{
        static ASSET: Asset = Asset {
            mime: $mime,
            gzip: include_bytes!(concat!(env!("VIMMER_WEB_DIR"), "/", $name, ".gz")),
            fingerprint: OnceLock::new(),
        };
        &ASSET
    }};
}
fn route(url: &str) -> Option<&'static Asset> {
    Some(match url.split('?').next()? {
        "/" | "/index.html" => asset!("index.html", "text/html; charset=utf-8"),
        "/canvas" | "/canvas/index.html" => asset!("canvas/index.html", "text/html; charset=utf-8"),
        "/guides" | "/guides/" | "/guides/index.html" => {
            asset!("guides/index.html", "text/html; charset=utf-8")
        }
        "/site.css" => asset!("site.css", "text/css; charset=utf-8"),
        "/guides/lesson.mjs" => asset!("guides/lesson.mjs", "text/javascript; charset=utf-8"),
        "/vimmer-preview.mjs" => asset!("vimmer-preview.mjs", "text/javascript; charset=utf-8"),
        "/vimmer-preview-core.mjs" => {
            asset!("vimmer-preview-core.mjs", "text/javascript; charset=utf-8")
        }
        "/vimmer-preview-core.d.mts" => {
            asset!("vimmer-preview-core.d.mts", "text/plain; charset=utf-8")
        }
        "/vimmer_preview_engine.js" => {
            asset!("vimmer_preview_engine.js", "text/javascript; charset=utf-8")
        }
        "/vimmer_preview_engine_bg.wasm" => {
            asset!("vimmer_preview_engine_bg.wasm", "application/wasm")
        }
        "/assets/vimmy.svg" => asset!("assets/vimmy.svg", "image/svg+xml"),
        "/assets/fonts/FiraMono-Medium.ttf" => {
            asset!("assets/fonts/FiraMono-Medium.ttf", "font/ttf")
        }
        "/assets/fonts/FiraMono-OFL.txt" => {
            asset!("assets/fonts/FiraMono-OFL.txt", "text/plain; charset=utf-8")
        }
        "/vimmer.js" => asset!("vimmer.js", "text/javascript; charset=utf-8"),
        "/vimmer_bg.wasm" => asset!("vimmer_bg.wasm", "application/wasm"),
        _ => return None,
    })
}

// No negotiation header: preserve the plain representation. Explicit entries override '*'.
fn choose_gzip<'a>(lines: impl Iterator<Item = &'a str>) -> Option<bool> {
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
    if gz > 0. && gz >= plain {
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
    if matches!(
        req.url().split('?').next(),
        Some("/play" | "/play/" | "/play/index.html" | "/canvas/")
    ) {
        let query = req
            .url()
            .find('?')
            .map(|i| &req.url()[i..])
            .filter(|query| query.bytes().all(|byte| byte.is_ascii_graphic()))
            .unwrap_or("");
        let location = header("Location", &format!("/canvas{query}"));
        return req.respond(Response::empty(308).with_header(location));
    }
    let Some(asset) = route(req.url()) else {
        return req.respond(Response::empty(404));
    };
    let values = |name| {
        req.headers()
            .iter()
            .filter(move |h| h.field.equiv(name))
            .map(|h| h.value.as_str())
    };
    let vary = header("Vary", "Accept-Encoding");
    let Some(gzip) = choose_gzip(values("Accept-Encoding")) else {
        return req.respond(Response::empty(406).with_header(vary));
    };
    let hash = asset.fingerprint.get_or_init(|| {
        let mut h = DefaultHasher::new();
        asset.gzip.hash(&mut h);
        h.finish()
    });
    let tag = format!("\"{hash:x}-{}\"", if gzip { "gzip" } else { "identity" });
    let cache = header("Cache-Control", "no-cache");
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
        (Box::new(asset.gzip), asset.gzip.len())
    } else {
        // Single-member gzip files from build.rs; all assets fit in 32 bits.
        let trailer = asset.gzip.last_chunk::<4>().expect("gzip trailer");
        (
            Box::new(GzDecoder::new(asset.gzip)),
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
            Some("--bind") => bind = value(args, &mut i, "--bind")?.parse()?,
            Some("--port") => port = value(args, &mut i, "--port")?.parse()?,
            _ => return Err("unknown serve option; use vimmer serve -h".into()),
        }
        i += 1
    }
    let server = Server::http((bind, port)).map_err(|e| e.to_string())?;
    println!("Vimmer: http://{}/", server.server_addr());
    for req in server.incoming_requests() {
        if let Err(e) = respond(req) {
            eprintln!("web response: {e}")
        }
    }
    Ok(())
}
