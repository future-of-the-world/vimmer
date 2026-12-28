use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    process::{Child, Command, Stdio},
    time::Duration,
};
struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn request(addr: SocketAddr, method: &str, path: &str, headers: &str) -> (String, Vec<u8>) {
    let mut socket = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        socket,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{headers}\r\n"
    )
    .unwrap();
    let mut stream = BufReader::new(socket);
    let mut head = String::new();
    loop {
        let mut line = String::new();
        assert!(stream.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        head += &line;
    }
    let mut body = Vec::new();
    stream.read_to_end(&mut body).unwrap();
    (head.to_ascii_lowercase(), body)
}
#[test]
fn embedded_server_negotiates_only_shipped_assets() {
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_vimmer"))
            .args(["serve", "--bind", "127.0.0.1", "--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut url = String::new();
    BufReader::new(server.0.stdout.take().unwrap())
        .read_line(&mut url)
        .unwrap();
    let addr = url
        .trim()
        .strip_prefix("Vimmer: http://")
        .unwrap()
        .trim_end_matches('/')
        .parse()
        .unwrap();
    let (plain, html) = request(addr, "GET", "/", "");
    assert!(plain.starts_with("http/1.1 200"));
    assert_eq!(
        html,
        include_bytes!(concat!(env!("VIMMER_WEB_DIR"), "/index.html"))
    );
    assert!(plain.contains("cache-control: no-cache"));
    let (head, manifest) = request(addr, "GET", "/asset-manifest.json", "");
    assert!(head.contains("cache-control: no-cache"));
    let manifest: std::collections::BTreeMap<String, String> =
        serde_json::from_slice(&manifest).unwrap();
    let immutable = "cache-control: public, max-age=31536000, immutable";
    let home = String::from_utf8_lossy(&html);
    assert!(home.contains(&manifest["home-nav.mjs"]));
    let typography = &manifest["typography.css"];
    for path in [
        "/",
        "/canvas",
        "/tour",
        "/gallery",
        "/privacy",
        "/terms",
        "/license",
        "/404.html",
    ] {
        let (_, html) = request(addr, "GET", path, "");
        assert!(
            String::from_utf8_lossy(&html).contains(typography),
            "{path}"
        );
    }
    let (_, css) = request(addr, "GET", typography, "");
    let css = String::from_utf8(css).unwrap();
    for font in [
        (
            "assets/fonts/FiraMono-Regular.ttf",
            include_bytes!("../assets/fonts/FiraMono-Regular.ttf").as_slice(),
        ),
        (
            "assets/fonts/FiraMono-Medium.ttf",
            include_bytes!("../assets/fonts/FiraMono-Medium.ttf").as_slice(),
        ),
    ] {
        let url = &manifest[font.0];
        assert!(css.contains(url));
        let (head, bytes) = request(addr, "GET", url, "");
        assert!(head.contains("content-type: font/ttf"));
        assert_eq!(bytes, font.1);
    }
    let phone = include_str!("../web/phone-entry.js").trim_end();
    let redirect = format!("<script data-phone-redirect>{phone}</script>");
    assert!(home.contains(&redirect));
    let (_, canvas) = request(addr, "GET", "/canvas", "");
    assert!(String::from_utf8_lossy(&canvas).contains(&redirect));
    let icon = &manifest["assets/vimmy-wallet.png"];
    assert!(home.contains(&format!(
        "rel=\"icon\" type=\"image/png\" sizes=\"180x180\" href=\"{icon}\""
    )));
    let (head, body) = request(addr, "GET", icon, "");
    assert!(head.starts_with("http/1.1 200"));
    assert!(head.contains("content-type: image/png"));
    assert_eq!(body, include_bytes!("../assets/vimmy-wallet.png"));
    for (path, expected) in [
        (
            "/canvas",
            include_bytes!(concat!(env!("VIMMER_WEB_DIR"), "/canvas/index.html")).as_slice(),
        ),
        (
            "/assets/vimmy.svg",
            include_bytes!("../assets/vimmy.svg").as_slice(),
        ),
        (
            "/assets/fonts/FiraMono-Medium.ttf",
            include_bytes!("../assets/fonts/FiraMono-Medium.ttf").as_slice(),
        ),
        (
            "/assets/fonts/FiraMono-OFL.txt",
            include_bytes!("../assets/fonts/FiraMono-OFL.txt").as_slice(),
        ),
        (
            "/vimmer-preview-renderer.d.mts",
            include_bytes!("../web/vimmer-preview-renderer.d.mts").as_slice(),
        ),
    ] {
        let (head, body) = request(addr, "GET", path, "");
        assert!(head.starts_with("http/1.1 200"), "{path}");
        assert_eq!(body, expected);
    }
    for path in ["/tour", "/tour/", "/tour/index.html"] {
        let (head, body) = request(addr, "GET", path, "");
        assert!(head.starts_with("http/1.1 200"), "{path}");
        assert!(head.contains("content-type: text/html"), "{path}");
        assert_eq!(
            body,
            include_bytes!(concat!(env!("VIMMER_WEB_DIR"), "/tour/index.html"))
        );
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains(&manifest["tour/lesson.mjs"]));
        assert!(body.contains(&redirect));
        assert!(body.contains(&manifest["return-home.mjs"]));
    }
    // The legal pages and the MIT notice are served; the colophon links them from every page.
    let license = &manifest["LICENSE.txt"];
    for path in [
        "/privacy",
        "/privacy/",
        "/terms",
        "/terms/",
        "/license",
        "/license/",
    ] {
        let (head, body) = request(addr, "GET", path, "");
        assert!(head.starts_with("http/1.1 200"), "{path}");
        assert!(head.contains("content-type: text/html"), "{path}");
        let page = std::fs::read(format!(
            "{}/{}/index.html",
            env!("VIMMER_WEB_DIR"),
            path.trim_matches('/')
        ))
        .unwrap();
        assert_eq!(body, page, "{path}");
        let body = String::from_utf8(body).unwrap();
        assert!(
            body.contains(&format!("rel=\"license\" href=\"{license}\"")),
            "{path}"
        );
        assert!(body.contains("<a href=\"/license\">License</a>"), "{path}");
        assert!(
            body.contains(concat!(
                "<a href=\"",
                env!("CARGO_PKG_REPOSITORY"),
                "\">GitHub</a>"
            )),
            "{path}"
        );
        assert!(body.contains(&manifest["legal.css"]), "{path}");
        assert!(body.contains(&manifest["return-home.mjs"]), "{path}");
        assert!(
            !body.contains("__VIMMER_") && !body.contains("<!-- VIMMER_"),
            "{path}"
        );
    }
    let (head, body) = request(addr, "GET", license, "");
    assert!(head.starts_with("http/1.1 200"));
    assert!(head.contains("content-type: text/plain"));
    assert_eq!(body, include_bytes!("../LICENSE"));
    // The license page shows the repository's LICENSE text in full, paragraph by paragraph.
    let (_, page) = request(addr, "GET", "/license", "");
    let page = String::from_utf8(page).unwrap();
    for paragraph in include_str!("../LICENSE").split("\n\n") {
        let paragraph = paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            !paragraph.is_empty() && page.contains(&paragraph),
            "{paragraph}"
        );
    }
    for path in ["/", "/tour", "/gallery", "/404.html"] {
        let (_, body) = request(addr, "GET", path, "");
        let body = String::from_utf8(body).unwrap();
        assert!(
            body.contains(&format!("rel=\"license\" href=\"{license}\"")),
            "{path}"
        );
        assert!(body.contains("<footer class=\"colophon\">"), "{path}");
        assert!(
            !body.contains("__VIMMER_") && !body.contains("<!-- VIMMER_"),
            "{path}"
        );
    }
    let (_, canvas) = request(addr, "GET", "/canvas", "");
    let canvas = String::from_utf8(canvas).unwrap();
    assert!(canvas.contains(&format!("rel=\"license\" href=\"{license}\"")));
    assert!(!canvas.contains("__VIMMER_") && !canvas.contains("<!-- VIMMER_"));
    assert!(String::from_utf8_lossy(&html).contains("href=\"/gallery\""));
    assert!(home.contains(">Gallery<span"));
    for path in ["/gallery", "/gallery/", "/gallery/index.html"] {
        let (head, body) = request(addr, "GET", path, "");
        assert!(head.starts_with("http/1.1 200"), "{path}");
        assert!(head.contains("content-type: text/html"));
        let body = String::from_utf8(body).unwrap();
        assert!(body.contains("<title>Gallery — Vimmer</title>"));
        assert!(body.contains(&manifest["gallery/gallery.mjs"]));
        assert!(body.contains("href=\"/\""));
        assert!(body.contains(&manifest["drawing-dialog.css"]));
        assert!(body.contains(&format!("<script>{phone}</script>")));
        assert!(!body.contains("<script data-phone-redirect>"));
        assert!(!body.contains(&manifest["return-home.mjs"]));
        let live = manifest.get("gallery/ton-live.mjs");
        let mock = manifest.get("gallery/ton-mock.mjs");
        assert!(live.is_none() || mock.is_none());
        let (mode, module) = if let Some(url) = live {
            ("live", url.as_str())
        } else if let Some(url) = mock {
            ("mock", url.as_str())
        } else {
            ("preview", "")
        };
        assert!(body.contains(&format!("data-mode=\"{mode}\"")));
        assert!(body.contains(&format!("data-ton-module=\"{module}\"")));
    }
    for path in [
        "/vimmers",
        "/collection",
        "/collection/",
        "/collection/tonconnect-manifest.json",
        "/gallery/tonconnect-manifest.json",
    ] {
        let (head, _) = request(addr, "GET", path, "");
        assert!(head.starts_with("http/1.1 404"), "{path}");
    }
    let (head, body) = request(addr, "GET", "/tonconnect-manifest.json", "");
    assert!(head.starts_with("http/1.1 200"));
    assert!(head.contains("content-type: application/json"));
    assert!(head.contains("cache-control: no-cache"));
    let wallet: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(wallet["url"], "https://vimmer.dev");
    assert_eq!(wallet["name"], "Vimmer");
    assert_eq!(
        wallet["iconUrl"],
        format!("https://vimmer.dev{}", manifest["assets/vimmy-wallet.png"])
    );
    let (head, _) = request(addr, "GET", "/canvas/", "");
    assert!(head.starts_with("http/1.1 308"));
    assert!(head.lines().any(|line| line == "location: /canvas"));
    let (head, _) = request(addr, "GET", "/canvas/?from=lesson-2", "");
    assert!(head.starts_with("http/1.1 308"));
    assert!(
        head.lines()
            .any(|line| line == "location: /canvas?from=lesson-2")
    );
    let (head, body) = request(addr, "GET", "/canvas?from=lesson-2", "");
    assert!(head.starts_with("http/1.1 200"));
    assert_eq!(
        body,
        include_bytes!(concat!(env!("VIMMER_WEB_DIR"), "/canvas/index.html"))
    );
    let canvas = String::from_utf8(body).unwrap();
    assert!(canvas.contains(&manifest["vimmer.js"]));
    assert!(canvas.contains(&manifest["drawing-handoff.mjs"]));
    let (head, handoff) = request(addr, "GET", &manifest["drawing-handoff.mjs"], "");
    assert!(head.starts_with("http/1.1 200"));
    let handoff = String::from_utf8(handoff).unwrap();
    assert!(handoff.contains("new URL('/gallery', location.origin)"));
    assert!(canvas.contains(&manifest["drawing-dialog.css"]));
    assert!(String::from_utf8_lossy(&html).contains(&manifest["site.css"]));
    let (glue_head, glue) = request(addr, "GET", &manifest["vimmer.js"], "");
    assert!(glue_head.contains(immutable));
    assert!(String::from_utf8_lossy(&glue).contains(&manifest["vimmer_bg.wasm"]));
    for (name, url) in &manifest {
        let Some((hash, logical)) = url
            .strip_prefix("/_immutable/")
            .and_then(|s| s.split_once('/'))
        else {
            panic!("unexpected manifest URL {url}");
        };
        assert_eq!(hash.len(), 32);
        assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(logical, name);
        let (head, body) = request(addr, "HEAD", url, "Accept-Encoding: br, gzip\r\n");
        assert!(
            head.starts_with("http/1.1 200") && head.contains(immutable),
            "{url}"
        );
        assert!(body.is_empty());
        if name.ends_with(".zlib") {
            assert!(canvas.contains(url));
            assert!(
                head.contains("content-length: 10225680") && !head.contains("content-encoding:")
            );
        }
    }
    assert_eq!(
        manifest.contains_key("assets/doom/freedoom1.wad.zlib"),
        cfg!(feature = "doom")
    );

    let (head, gz) = request(
        addr,
        "GET",
        "/index.html?v=1",
        "Accept-Encoding: br, gzip\r\n",
    );
    assert!(head.contains("content-encoding: gzip"));
    assert!(head.contains("vary: accept-encoding"));
    let mut decoded = vec![];
    flate2::read::GzDecoder::new(gz.as_slice())
        .read_to_end(&mut decoded)
        .unwrap();
    assert_eq!(decoded, html);
    let tag = head.lines().find_map(|s| s.strip_prefix("etag: ")).unwrap();
    let conditional = format!("If-None-Match: W/{tag}\r\n");
    let (cached, body) = request(
        addr,
        "GET",
        "/",
        &format!("Accept-Encoding: gzip\r\n{conditional}"),
    );
    assert!(cached.starts_with("http/1.1 304"));
    assert!(body.is_empty());
    assert!(
        request(addr, "GET", "/", &conditional)
            .0
            .starts_with("http/1.1 200")
    );
    let (preview_head, preview_wasm) = request(
        addr,
        "GET",
        &manifest["vimmer_preview_engine_bg.wasm"],
        "Accept-Encoding: gzip\r\n",
    );
    assert!(preview_head.contains("content-type: application/wasm"));
    let (glue_head, preview_glue) = request(
        addr,
        "GET",
        "/vimmer_preview_engine.js",
        "Accept-Encoding: gzip\r\n",
    );
    assert!(glue_head.contains("content-type: text/javascript"));
    let (_, preview_renderer) = request(
        addr,
        "GET",
        "/vimmer-preview-renderer.mjs",
        "Accept-Encoding: gzip\r\n",
    );
    assert!(
        preview_wasm.len() + preview_glue.len() + preview_renderer.len() < 50 * 1024,
        "standalone preview library must stay under 50 KiB gzipped"
    );

    let (head, body) = request(
        addr,
        "HEAD",
        &manifest["vimmer_bg.wasm"],
        "Accept-Encoding: gzip\r\n",
    );
    assert!(head.contains(immutable));
    assert!(head.contains("content-type: application/wasm"));
    assert!(head.contains("content-length:"));
    assert!(body.is_empty());
    assert!(
        request(addr, "HEAD", "/vimmer.js", "")
            .0
            .contains("content-type: text/javascript")
    );
    assert!(
        !request(addr, "GET", "/", "Accept-Encoding: gzip;q=0, *;q=1\r\n")
            .0
            .contains("content-encoding:")
    );
    assert!(
        request(addr, "GET", "/", "Accept-Encoding: *;q=0\r\n")
            .0
            .starts_with("http/1.1 406")
    );
    assert!(request(addr, "POST", "/", "").0.starts_with("http/1.1 405"));
    for path in [
        "/play",
        "/play/",
        "/play/index.html",
        "/play?start=test",
        "/docs/",
        "/docs/guides/",
        "/guides",
        "/guides/",
        "/guides/index.html",
        "/guides/lesson.mjs",
        "/Cargo.toml",
        "/../Cargo.toml",
        "/%2e%2e/Cargo.toml",
        "/vimmer.js.gz",
    ] {
        assert!(request(addr, "GET", path, "").0.starts_with("http/1.1 404"));
    }
}
