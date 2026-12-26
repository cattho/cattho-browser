//! Protocolo local `cattho://` y utilidades de URL del WebView.
//!
//! Hay dos "servidores" locales, ambos servidos desde Rust sin tocar la red:
//! 1. `cattho://ui/...`  -> HTML/CSS/JS de la barra del navegador (embebidos con `include_str!`).
//! 2. `cattho://home`, `cattho://blocked?...` -> páginas de contenido locales.
//!
//! En Windows, `wry` implementa los protocolos custom como workaround de WebView2:
//! `cattho://home` viaja internamente como `http://cattho.home/` y wry lo revierte antes de
//! llamar al handler. Por eso aceptamos ambas formas al reconocer la URL de la UI y al
//! normalizar lo que se muestra en la barra de direcciones.

use std::borrow::Cow;

use url::Url;
use wry::http::{
    header::{CACHE_CONTROL, CONTENT_TYPE},
    Response, StatusCode,
};

use crate::pages::{LocalPage, PageCache};

/// URL inicial de la WebView de la barra. Su origen lógico es `cattho://ui`.
pub const UI_URL: &str = "cattho://ui/index.html";

const INDEX_HTML: &str = include_str!("ui/index.html");
const STYLES_CSS: &str = include_str!("ui/styles.css");
const APP_JS: &str = include_str!("ui/app.js");

fn response(
    status: StatusCode,
    content_type: &'static str,
    body: Cow<'static, [u8]>,
) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, content_type)
        .header(CACHE_CONTROL, "no-store")
        .body(body)
        .expect("respuesta con estado y cabeceras constantes válidas")
}

/// Sirve los assets de la barra (`cattho://ui/...`). Solo los tres archivos conocidos.
pub fn serve_ui_asset(path: &str) -> Response<Cow<'static, [u8]>> {
    match path {
        "/" | "/index.html" => response(
            StatusCode::OK,
            "text/html; charset=utf-8",
            Cow::Borrowed(INDEX_HTML.as_bytes()),
        ),
        "/styles.css" => response(
            StatusCode::OK,
            "text/css; charset=utf-8",
            Cow::Borrowed(STYLES_CSS.as_bytes()),
        ),
        "/app.js" => response(
            StatusCode::OK,
            "text/javascript; charset=utf-8",
            Cow::Borrowed(APP_JS.as_bytes()),
        ),
        _ => response(
            StatusCode::NOT_FOUND,
            "text/plain; charset=utf-8",
            Cow::Borrowed(b"No encontrado"),
        ),
    }
}

/// Sirve una página local de contenido (`cattho://home`, `cattho://blocked?...`).
///
/// Usa la misma `PageCache` que `CacheHandler`, así que una página que la cadena de red ya
/// resolvió como `ServeLocal` se entrega desde memoria sin volver a renderizarla.
pub fn serve_local_page(uri: &str, cache: &PageCache) -> Response<Cow<'static, [u8]>> {
    let Ok(url) = Url::parse(uri) else {
        return response(
            StatusCode::BAD_REQUEST,
            "text/plain; charset=utf-8",
            Cow::Borrowed(b"URI local invalida"),
        );
    };
    let Some(page) = LocalPage::from_url(&url) else {
        return response(
            StatusCode::NOT_FOUND,
            "text/plain; charset=utf-8",
            Cow::Borrowed(b"Pagina local no encontrada"),
        );
    };

    let (html, _from_cache) = cache.get_or_render(&page);
    response(
        StatusCode::OK,
        "text/html; charset=utf-8",
        Cow::Owned(html.into_bytes()),
    )
}

/// La WebView de la barra solo puede navegar dentro de su propia UI.
///
/// Acepta la URL nativa (`cattho://ui/...`), la forma workaround de Windows
/// (`http://cattho.ui/...`) y `about:blank` (estado inicial de algunos motores).
pub fn is_ui_url(url: &str) -> bool {
    url == "about:blank"
        || url.starts_with("cattho://ui/")
        || url.starts_with("http://cattho.ui/")
        || url.starts_with("https://cattho.ui/")
}

/// Convierte una URL tal como la reporta el WebView en una URL canónica para la barra.
///
/// - Revierte el workaround de Windows solo para hosts locales conocidos (`home`, `newtab`,
///   `blocked`, `ui`): `http://cattho.home/` -> `cattho://home`.
/// - Canonicaliza las páginas locales (`cattho://blocked/?...` -> `cattho://blocked?...`).
/// - Deja intactas las URLs http(s) normales, incluidos dominios reales como
///   `https://cattho.example.com/`.
pub fn normalize_display_url(raw: &str) -> String {
    let reverted = raw
        .strip_prefix("http://cattho.")
        .or_else(|| raw.strip_prefix("https://cattho."))
        .map(|rest| format!("cattho://{rest}"));

    if let Some(reverted) = reverted {
        if let Ok(url) = Url::parse(&reverted) {
            if let Some(page) = LocalPage::from_url(&url) {
                return page.to_url().to_string();
            }
            if url.host_str() == Some("ui") {
                return reverted;
            }
        }
    }
    raw.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normaliza_url_de_workaround_windows() {
        assert_eq!(normalize_display_url("http://cattho.home/"), "cattho://home");
        assert_eq!(
            normalize_display_url("http://cattho.newtab/"),
            "cattho://home"
        );
        assert_eq!(
            normalize_display_url("https://cattho.ui/index.html"),
            "cattho://ui/index.html"
        );
        assert_eq!(
            normalize_display_url("http://cattho.blocked/?url=https%3A%2F%2Fexample.com&reason=x"),
            "cattho://blocked?url=https%3A%2F%2Fexample.com&reason=x"
        );
    }

    #[test]
    fn no_toca_urls_remotas() {
        assert_eq!(
            normalize_display_url("https://example.com/x"),
            "https://example.com/x"
        );
        assert_eq!(
            normalize_display_url("https://cattho.example.com/x"),
            "https://cattho.example.com/x"
        );
    }

    #[test]
    fn valida_urls_de_la_ui() {
        assert!(is_ui_url(UI_URL));
        assert!(is_ui_url("http://cattho.ui/index.html"));
        assert!(is_ui_url("about:blank"));
        assert!(!is_ui_url("https://example.com/"));
        assert!(!is_ui_url("cattho://home"));
        assert!(!is_ui_url("file:///etc/passwd"));
    }
}
