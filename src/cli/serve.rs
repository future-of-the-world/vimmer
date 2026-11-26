use super::{Result, value};
use flate2::read::GzDecoder;
use std::{ffi::OsString, net::Ipv4Addr};
use tiny_http::{Header, Method, Response, Server, StatusCode};

pub(super) const HELP: &str = "vimmer serve [--bind ADDRESS] [--port PORT]\nServe the embedded web app until Ctrl-C, without opening a browser. No asset directory required.\n--bind ADDRESS   IPv4 listening address (default 127.0.0.1).\n--port PORT      TCP port 0..65535 (default 8000); 0 selects a free port.\nExample: vimmer serve --bind 0.0.0.0 --port 8080 (use the computer's LAN IP in the browser)";
macro_rules! asset {
    ($name:literal) => {
        include_bytes!(concat!(env!("VIMMER_WEB_DIR"), "/", $name, ".gz")).as_slice()
    };
}
fn route(url: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match url.split('?').next()? {
        "/" | "/index.html" => ("text/html; charset=utf-8", asset!("index.html")),
        "/vimmer.js" => ("text/javascript; charset=utf-8", asset!("vimmer.js")),
        "/vimmer_bg.wasm" => ("application/wasm", asset!("vimmer_bg.wasm")),
        _ => return None,
    })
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
        let result = if !matches!(req.method(), Method::Get | Method::Head) {
            req.respond(Response::empty(405))
        } else if let Some((mime, data)) = route(req.url()) {
            let header = Header::from_bytes("Content-Type", mime).expect("constant MIME type");
            // Send an identity representation for every client, streaming from compressed storage.
            req.respond(Response::new(
                StatusCode(200),
                vec![header],
                GzDecoder::new(data),
                None,
                None,
            ))
        } else {
            req.respond(Response::empty(404))
        };
        if let Err(e) = result {
            eprintln!("web response: {e}")
        }
    }
    Ok(())
}
