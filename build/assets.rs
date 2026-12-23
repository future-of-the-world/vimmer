//! Package a dependency-ordered, content-addressed static site and its embedded routes.
use std::{collections::BTreeMap, env, fmt::Write as _, fs, io, path::Path};

pub const DOOM: &str = "assets/doom/freedoom1.wad.zlib";

fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap() {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "ttf" => "font/ttf",
        "json" => "application/json",
        "zlib" => "application/octet-stream",
        "txt" | "mts" | "vms" => "text/plain; charset=utf-8",
        _ => unreachable!("asset MIME for {name}"),
    }
}

struct Sites {
    site: String,
    gallery: String,
}

// Each TON network has its own pair of sites. Builds bake their origins into the
// pages, so a release cannot link its visitors into another environment.
fn sites(network: &str) -> io::Result<Sites> {
    let origins: serde_json::Value =
        serde_json::from_str(&fs::read_to_string("deploy/origins.json")?)?;
    let origin = |site: &str| -> io::Result<String> {
        origins[network][site]
            .as_str()
            .filter(|value| value.starts_with("https://"))
            .map(str::to_owned)
            .ok_or_else(|| {
                io::Error::other(format!(
                    "deploy/origins.json: {network} must define https origins for vimmer and vimmers"
                ))
            })
    };
    Ok(Sites {
        site: origin("vimmer")?,
        gallery: origin("vimmers")?,
    })
}

struct Site<'a> {
    root: &'a Path,
    urls: BTreeMap<&'static str, String>,
    files: Vec<String>,
    sites: Sites,
    repository: Option<String>,
}

impl Site<'_> {
    fn asset(&mut self, name: &'static str, bytes: &[u8]) -> io::Result<()> {
        let hash = blake3::hash(bytes).to_hex();
        let file = format!("_immutable/{}/{name}", &hash[..32]);
        self.write(&file, bytes)?;
        self.urls.insert(name, format!("/{file}"));
        Ok(())
    }

    fn write(&mut self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let dest = self.root.join(name);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::write(dest, bytes)?;
        self.files.push(name.into());
        Ok(())
    }

    fn linked(&self, source: impl AsRef<Path>, links: &[(&str, &str)]) -> io::Result<String> {
        let mut text = fs::read_to_string(source)?;
        for &(token, name) in links {
            replace(&mut text, token, &self.urls[name])?;
        }
        self.origins(&mut text);
        Ok(text)
    }

    fn origins(&self, text: &mut String) {
        *text = text.replace("__VIMMER_SITE_ORIGIN__", &self.sites.site);
        *text = text.replace("__VIMMER_GALLERY_ORIGIN__", &self.sites.gallery);
    }

    // Legal links are the same on both sites; the pages themselves live on the Vimmer site.
    fn legal(&self, text: &mut String) -> io::Result<()> {
        replace(text, "__VIMMER_LICENSE__", &self.urls["LICENSE.txt"])?;
        // The colophon offers the repository only once the manifest names one. Optional tokens are
        // removed where they have nothing to show: Canvas has no colophon, Doom may be disabled.
        let source = self.repository.as_deref().map_or(String::new(), |repository| {
            format!(
                "<span aria-hidden=\"true\">·</span>\
                 <a href=\"{repository}\">Source<span class=\"selection-arrow\" aria-hidden=\"true\">→</span></a>"
            )
        });
        *text = text.replace("<!-- VIMMER_SOURCE -->", &source);
        *text = text.replace(
            "__VIMMER_FONT_LICENSE__",
            &self.urls["assets/fonts/FiraMono-OFL.txt"],
        );
        let credits = match (
            self.urls.get("assets/doom/Freedoom-LICENSE.txt"),
            self.urls.get("assets/doom/NeuroDoom-LICENSE.txt"),
        ) {
            (Some(freedoom), Some(neurodoom)) => format!(
                "<li><a href=\"{freedoom}\">Freedoom: Phase 1</a> — BSD 3-Clause License</li>\
                 <li><a href=\"{neurodoom}\">NeuroDoom</a> — BSD 3-Clause License</li>"
            ),
            _ => String::new(),
        };
        *text = text.replace("<!-- VIMMER_DOOM_CREDITS -->", &credits);
        Ok(())
    }

    fn routes(&self) -> io::Result<()> {
        let mut source = String::from("match path {\n");
        for (alias, path) in [
            ("/", "index.html"),
            ("/canvas", "canvas/index.html"),
            ("/tour", "tour/index.html"),
            ("/tour/", "tour/index.html"),
            ("/status", "vimmers/status.html"),
            ("/vimmers", "vimmers/index.html"),
            ("/vimmers/", "vimmers/index.html"),
            ("/privacy", "privacy/index.html"),
            ("/privacy/", "privacy/index.html"),
            ("/terms", "terms/index.html"),
            ("/terms/", "terms/index.html"),
            ("/license", "license/index.html"),
            ("/license/", "license/index.html"),
        ] {
            writeln!(source, "{alias:?} => asset!({path:?}, {:?}),", mime(path)).unwrap();
        }
        for path in self
            .files
            .iter()
            .filter(|path| !path.starts_with("_immutable/"))
        {
            writeln!(
                source,
                "{:?} => asset!({path:?}, {:?}),",
                format!("/{path}"),
                mime(path)
            )
            .unwrap();
        }
        for (name, path) in &self.urls {
            let kind = if *name == DOOM { ", identity" } else { "" };
            // Preserve fixed asset aliases in the local server for older tooling.
            // The published HTML references only the immutable URLs.
            writeln!(
                source,
                "{:?} | {path:?} => asset!({:?}, {:?}{kind}),",
                format!("/{name}"),
                &path[1..],
                mime(name)
            )
            .unwrap();
        }
        source += "_ => return None,\n}";
        fs::write(self.root.join("routes.rs"), source)
    }
}

fn replace(text: &mut String, token: &str, value: &str) -> io::Result<()> {
    if !text.contains(token) {
        return Err(io::Error::other(format!(
            "missing web asset reference {token}"
        )));
    }
    *text = text.replace(token, value);
    Ok(())
}

pub struct Artifacts {
    pub files: Vec<String>,
    pub legacy_paths: Vec<&'static str>,
}

pub fn prepare(
    root: &Path,
    doom: bool,
    ton_mode: Option<&str>,
    network: &str,
) -> io::Result<Artifacts> {
    let mut site = Site {
        root,
        urls: BTreeMap::new(),
        files: Vec::new(),
        sites: sites(network)?,
        // Cargo exports the manifest's repository to the build script; absent means no Source link yet.
        repository: env::var("CARGO_PKG_REPOSITORY")
            .ok()
            .filter(|repository| repository.starts_with("https://")),
    };
    for name in [
        "assets/vimmy.svg",
        "assets/vimmy.vms",
        "assets/vimmy-wallet.png",
        "assets/fonts/FiraMono-Medium.ttf",
        "assets/fonts/FiraMono-Regular.ttf",
        "assets/fonts/FiraMono-OFL.txt",
    ] {
        site.asset(name, &fs::read(name)?)?;
    }
    // The MIT notice travels with every copy of the site: each page head links it and the Terms credits name it.
    site.asset("LICENSE.txt", &fs::read("LICENSE")?)?;
    if doom {
        site.asset(DOOM, &fs::read("src/doom/data/freedoom1.wad.zlib")?)?;
        for (name, source) in [
            (
                "assets/doom/Freedoom-LICENSE.txt",
                "src/doom/data/Freedoom-LICENSE",
            ),
            (
                "assets/doom/NeuroDoom-LICENSE.txt",
                "src/doom/data/NeuroDoom-LICENSE",
            ),
        ] {
            site.asset(name, &fs::read(source)?)?;
        }
    }
    for (wasm, js) in [
        ("vimmer_bg.wasm", "vimmer.js"),
        ("vimmer_preview_engine_bg.wasm", "vimmer_preview_engine.js"),
    ] {
        site.asset(wasm, &fs::read(root.join(wasm))?)?;
        let glue = site.linked(root.join(js), &[(wasm, wasm)])?;
        site.asset(js, glue.as_bytes())?;
    }
    for (name, links) in [
        (
            "typography.css",
            &[
                (
                    "/assets/fonts/FiraMono-Regular.ttf",
                    "assets/fonts/FiraMono-Regular.ttf",
                ),
                (
                    "/assets/fonts/FiraMono-Medium.ttf",
                    "assets/fonts/FiraMono-Medium.ttf",
                ),
            ][..],
        ),
        ("site.css", &[][..]),
        ("legal.css", &[][..]),
        ("pointer-focus.mjs", &[][..]),
        ("tour/scripts.mjs", &[][..]),
        ("drawing-handoff.mjs", &[][..]),
        ("drawing-dialog.css", &[][..]),
        ("drawing-dialog.mjs", &[][..]),
        ("canvas-gestures.mjs", &[][..]),
        ("canvas-text.mjs", &[][..]),
        (
            "home-nav.mjs",
            &[("./pointer-focus.mjs", "pointer-focus.mjs")][..],
        ),
        ("return-home.mjs", &[][..]),
        ("vimmer-preview-core.d.mts", &[][..]),
        (
            "vimmer-preview-core.mjs",
            &[("./vimmer_preview_engine.js", "vimmer_preview_engine.js")][..],
        ),
        (
            "vimmer-preview.mjs",
            &[("./vimmer-preview-core.mjs", "vimmer-preview-core.mjs")][..],
        ),
        ("vimmers/status.css", &[][..]),
        ("vimmers/status.mjs", &[][..]),
        ("vimmers/gallery.css", &[][..]),
        ("vimmers/draft-store.mjs", &[][..]),
        (
            "vimmers/gallery.mjs",
            &[
                ("../vimmer-preview-core.mjs", "vimmer-preview-core.mjs"),
                ("../pointer-focus.mjs", "pointer-focus.mjs"),
                ("../drawing-handoff.mjs", "drawing-handoff.mjs"),
                ("../drawing-dialog.mjs", "drawing-dialog.mjs"),
                ("./draft-store.mjs", "vimmers/draft-store.mjs"),
            ][..],
        ),
        (
            "tour/lesson.mjs",
            &[
                ("../vimmer-preview-core.mjs", "vimmer-preview-core.mjs"),
                ("../pointer-focus.mjs", "pointer-focus.mjs"),
                ("./scripts.mjs", "tour/scripts.mjs"),
                ("../vimmer-preview.mjs", "vimmer-preview.mjs"),
            ][..],
        ),
    ] {
        let text = site.linked(Path::new("web").join(name), links)?;
        site.asset(name, text.as_bytes())?;
    }
    if ton_mode.is_some() {
        let name = "vimmers/ton-live.mjs";
        site.asset(name, &fs::read(root.join(name))?)?;
    }
    // Wallets fetch this stable URL without the browser's HTML or asset manifest.
    site.write(
        "tonconnect-manifest.json",
        &serde_json::to_vec_pretty(&serde_json::json!({
            "url": site.sites.gallery,
            "name": "Vimmers",
            "iconUrl": format!("{}{}", site.sites.gallery, site.urls["assets/vimmy-wallet.png"]),
        }))?,
    )?;
    site.write(
        "asset-manifest.json",
        &serde_json::to_vec_pretty(&site.urls)?,
    )?;
    let icon = ("/assets/vimmy.svg", "assets/vimmy.svg");
    let css = ("/site.css", "site.css");
    let legal_css = ("/legal.css", "legal.css");
    let typography = ("/typography.css", "typography.css");
    let escape = ("/return-home.mjs", "return-home.mjs");
    // Run the phone redirect before desktop scripts without adding a blocking request.
    let phone_entry = fs::read_to_string("web/phone-entry.js")?;
    for (name, links) in [
        (
            "index.html",
            &[
                ("/assets/vimmy-wallet.png", "assets/vimmy-wallet.png"),
                typography,
                css,
                ("/home-nav.mjs", "home-nav.mjs"),
            ][..],
        ),
        (
            "tour/index.html",
            &[
                icon,
                typography,
                css,
                escape,
                ("/tour/lesson.mjs", "tour/lesson.mjs"),
            ][..],
        ),
        (
            "canvas/index.html",
            &[
                icon,
                typography,
                ("./vimmer.js", "vimmer.js"),
                ("/canvas-gestures.mjs", "canvas-gestures.mjs"),
                ("/canvas-text.mjs", "canvas-text.mjs"),
                ("/tour/scripts.mjs", "tour/scripts.mjs"),
                ("/pointer-focus.mjs", "pointer-focus.mjs"),
                ("/drawing-handoff.mjs", "drawing-handoff.mjs"),
                ("/drawing-dialog.mjs", "drawing-dialog.mjs"),
                ("/drawing-dialog.css", "drawing-dialog.css"),
            ][..],
        ),
        (
            "vimmers/index.html",
            &[
                icon,
                typography,
                css,
                ("/drawing-dialog.css", "drawing-dialog.css"),
                ("/vimmers/gallery.css", "vimmers/gallery.css"),
                ("/vimmers/gallery.mjs", "vimmers/gallery.mjs"),
            ][..],
        ),
        (
            "vimmers/status.html",
            &[
                icon,
                typography,
                css,
                ("/vimmers/status.css", "vimmers/status.css"),
                ("/vimmers/status.mjs", "vimmers/status.mjs"),
            ][..],
        ),
        (
            "privacy/index.html",
            &[icon, typography, css, legal_css, escape][..],
        ),
        (
            "terms/index.html",
            &[icon, typography, css, legal_css, escape][..],
        ),
        (
            "license/index.html",
            &[icon, typography, css, legal_css, escape][..],
        ),
        ("404.html", &[typography][..]),
    ] {
        let mut text = site.linked(Path::new("web").join(name), links)?;
        if text.contains("/* PHONE_ENTRY */") {
            replace(&mut text, "/* PHONE_ENTRY */", phone_entry.trim_end())?;
        }
        if name == "vimmers/index.html" {
            replace(
                &mut text,
                "__VIMMER_TON_MODE__",
                ton_mode.unwrap_or("preview"),
            )?;
            let module = ton_mode
                .and_then(|mode| site.urls.get(format!("vimmers/ton-{mode}.mjs").as_str()))
                .map_or("", String::as_str);
            replace(&mut text, "__VIMMER_TON_MODULE__", module)?;
        }
        if name == "canvas/index.html" {
            // Embed the 404 layout so the WebGL fallback needs no second request.
            let page = fs::read_to_string("web/404.html")?;
            for (tag, token) in [
                ("style", "/* ERROR_STYLE */"),
                ("main", "<!-- ERROR_BODY -->"),
            ] {
                let content = page
                    .split_once(&format!("<{tag}>"))
                    .and_then(|(_, rest)| rest.split_once(&format!("</{tag}>")))
                    .ok_or_else(|| io::Error::other(format!("missing {tag} in web/404.html")))?
                    .0;
                replace(&mut text, token, content)?;
            }
            replace(&mut text, "Page not found", "WebGL2 required")?;
            replace(
                &mut text,
                "Vimmy couldn’t find this page",
                "Vimmy needs WebGL2 to draw",
            )?;
            replace(
                &mut text,
                "<!-- SITE_DOMAIN -->Home",
                site.sites.site.trim_start_matches("https://"),
            )?;
            let doom_url = site.urls.get(DOOM).map(serde_json::to_string).transpose()?;
            replace(
                &mut text,
                "/* DOOM_ASSET */ null",
                doom_url.as_deref().unwrap_or("null"),
            )?;
        }
        // Canvas embeds the 404 body, whose colophon carries its own origin tokens, so origins
        // and legal links are resolved after that embedding.
        site.origins(&mut text);
        site.legal(&mut text)?;
        site.write(name, text.as_bytes())?;
    }
    site.write("webp/vimmy.webp", &fs::read("web/webp/vimmy.webp")?)?;
    site.routes()?;
    Ok(Artifacts {
        files: site.files,
        legacy_paths: site.urls.into_keys().collect(),
    })
}
