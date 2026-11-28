//! Fetch the IWAD only after an admitted Doom paste. The browser owns the retry cache.
use super::play::WAD_BYTES;
use js_sys::Uint8Array;
use miniz_oxide::inflate::{
    TINFLStatus,
    core::{DecompressorOxide, decompress, inflate_flags::*},
};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{AbortController, AbortSignal, RequestInit, Response};

const IWAD_BYTES: u32 = 10_225_680;
type ResultSlot = Rc<RefCell<Option<Result<Uint8Array, &'static str>>>>;

struct Download {
    abort: AbortController,
    result: ResultSlot,
}

thread_local! {
    static URL: RefCell<Option<String>> = const { RefCell::new(None) };
    static DOWNLOAD: RefCell<Option<Download>> = const { RefCell::new(None) };
}

pub(crate) fn set_url(url: Option<String>) {
    URL.set(url);
}

pub(super) fn status(message: Option<&str>) {
    let Some(node) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id("doom-status"))
    else {
        return;
    };
    node.set_text_content(message);
    let _ = if message.is_some() {
        node.remove_attribute("hidden")
    } else {
        node.set_attribute("hidden", "")
    };
}

pub(super) fn start() -> Result<(), &'static str> {
    let url = URL
        .with_borrow(Clone::clone)
        .ok_or("Missing Doom asset URL")?;
    let abort = AbortController::new().map_err(|_| "Cannot start Doom download")?;
    let signal = abort.signal();
    let result = ResultSlot::default();
    DOWNLOAD.set(Some(Download {
        abort,
        result: result.clone(),
    }));
    spawn_local(async move {
        let download = fetch(&url, &signal).await;
        *result.borrow_mut() = Some(download);
    });
    Ok(())
}

async fn fetch(url: &str, signal: &AbortSignal) -> Result<Uint8Array, &'static str> {
    let window = web_sys::window().ok_or("Missing browser window")?;
    let init = RequestInit::new();
    init.set_signal(Some(signal));
    let response = JsFuture::from(window.fetch_with_str_and_init(url, &init))
        .await
        .map_err(|_| "Doom download failed")?
        .dyn_into::<Response>()
        .map_err(|_| "Invalid Doom response")?;
    if !response.ok() {
        return Err("Doom download failed");
    }
    let bytes = response
        .array_buffer()
        .map_err(|_| "Cannot read Doom download")?;
    let bytes = JsFuture::from(bytes)
        .await
        .map_err(|_| "Cannot read Doom download")?;
    let bytes = Uint8Array::new(&bytes);
    if bytes.length() != IWAD_BYTES {
        return Err("Unexpected Doom asset size");
    }
    Ok(bytes)
}

// Decode from a browser-owned ArrayBuffer into a single exact-size Wasm WAD.
// Copy at most one chunk into Wasm at a time rather than allocating a second
// 10 MB compressed image or growing/reallocating the 29 MB output.
pub(super) fn inflate(iwad: Uint8Array) -> Result<Vec<u8>, &'static str> {
    const CHUNK: usize = 64 * 1024;
    let mut input = vec![0; CHUNK];
    let mut wad = vec![0; WAD_BYTES];
    let mut decoder = Box::<DecompressorOxide>::default();
    let mut output = 0;
    for start in (0..IWAD_BYTES).step_by(CHUNK) {
        let end = (start + CHUNK as u32).min(IWAD_BYTES);
        let chunk = &mut input[..(end - start) as usize];
        iwad.subarray(start, end).copy_to(chunk);
        let mut flags = TINFL_FLAG_PARSE_ZLIB_HEADER | TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
        if end < IWAD_BYTES {
            flags |= TINFL_FLAG_HAS_MORE_INPUT;
        }
        let (status, used, written) = decompress(&mut decoder, chunk, &mut wad, output, flags);
        output += written;
        match status {
            TINFLStatus::NeedsMoreInput if used == chunk.len() && end < IWAD_BYTES => (),
            TINFLStatus::Done
                if used == chunk.len() && end == IWAD_BYTES && output == WAD_BYTES =>
            {
                return Ok(wad);
            }
            _ => break,
        }
    }
    Err("Invalid Freedoom IWAD")
}

pub(super) fn busy() -> bool {
    DOWNLOAD.with_borrow(Option::is_some)
}

pub(super) fn poll() -> Option<Result<Uint8Array, &'static str>> {
    let result = DOWNLOAD.with_borrow(|download| download.as_ref()?.result.borrow_mut().take());
    if result.is_some() {
        DOWNLOAD.take();
    }
    result
}

pub(super) fn cancel() {
    if let Some(download) = DOWNLOAD.take() {
        download.abort.abort();
    }
}
