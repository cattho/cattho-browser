//! Páginas locales de Cattho (`cattho://home`, `cattho://blocked`) y su caché en memoria.
//!
//! Estas páginas las genera Rust y las sirve el protocolo custom `cattho://`.
//! No tienen JavaScript ni recursos externos: HTML + CSS embebidos y nada más.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use url::Url;

const HOME_TEMPLATE: &str = include_str!("templates/home.html");
const BLOCKED_TEMPLATE: &str = include_str!("templates/blocked.html");

/// Máximo de páginas locales renderizadas que se conservan en memoria.
const MAX_CACHED_PAGES: usize = 32;

/// Campos de texto que aceptamos desde una URL/consulta, acotados para evitar páginas gigantes.
const MAX_FIELD_CHARS: usize = 400;

/// Páginas locales reconocidas por el navegador.
///
/// Es una lista blanca: cualquier otro `cattho://...` se rechaza en la cadena de red.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LocalPage {
    Home,
    Blocked { attempted: String, reason: String },
}

impl LocalPage {
    /// Página de bloqueo con la URL intentada y el motivo ya en lenguaje humano.
    pub fn blocked(attempted: impl Into<String>, reason: impl Into<String>) -> Self {
        let attempted = truncate_field(&attempted.into());
        let reason = truncate_field(&reason.into());
        Self::Blocked {
            attempted: if attempted.is_empty() {
                "(desconocida)".to_string()
            } else {
                attempted
            },
            reason: if reason.is_empty() {
                "Navegación bloqueada por la política de Cattho.".to_string()
            } else {
                reason
            },
        }
    }

    /// Convierte una URL `cattho://...` en una página local válida (o `None`).
    pub fn from_url(url: &Url) -> Option<Self> {
        if url.scheme() != "cattho" {
            return None;
        }
        match url.host_str()?.to_ascii_lowercase().as_str() {
            "home" | "newtab" => Some(Self::Home),
            "blocked" => {
                let mut attempted = String::new();
                let mut reason = String::new();
                for (key, value) in url.query_pairs() {
                    match key.as_ref() {
                        "url" => attempted = value.into_owned(),
                        "reason" => reason = value.into_owned(),
                        _ => {}
                    }
                }
                Some(Self::blocked(attempted, reason))
            }
            _ => None,
        }
    }

    /// URL canónica de la página (con query params correctamente codificados).
    pub fn to_url(&self) -> Url {
        match self {
            Self::Home => Url::parse("cattho://home").expect("URL local constante"),
            Self::Blocked { attempted, reason } => {
                let mut url = Url::parse("cattho://blocked").expect("URL local constante");
                url.query_pairs_mut()
                    .append_pair("url", attempted)
                    .append_pair("reason", reason);
                url
            }
        }
    }

    /// HTML completo y autocontenido de la página.
    pub fn render(&self) -> String {
        match self {
            Self::Home => HOME_TEMPLATE.to_string(),
            Self::Blocked { attempted, reason } => {
                let reason_html = escape_html(reason);
                let attempted_html = escape_html(attempted);
                fill_template(
                    BLOCKED_TEMPLATE,
                    &[("REASON", &reason_html), ("ATTEMPTED", &attempted_html)],
                )
            }
        }
    }
}

/// Caché LRU muy pequeña para las páginas locales ya renderizadas.
///
/// - La usan `CacheHandler` (cadena de red) y el handler del protocolo `cattho://`.
/// - En navegación remota esta caché no se usa: el caché HTTP real lo gestiona el WebView nativo.
pub struct PageCache {
    inner: Mutex<CacheInner>,
}

struct CacheInner {
    entries: HashMap<LocalPage, String>,
    order: VecDeque<LocalPage>,
}

impl PageCache {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(CacheInner {
                entries: HashMap::new(),
                order: VecDeque::new(),
            }),
        }
    }

    /// Devuelve `(html, estaba_en_cache)`. Si no estaba, la renderiza y la inserta.
    pub fn get_or_render(&self, page: &LocalPage) -> (String, bool) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if let Some(html) = inner.entries.get(page) {
            let html = html.clone();
            // LRU simple: mover al final de la cola.
            if let Some(pos) = inner.order.iter().position(|p| p == page) {
                if let Some(item) = inner.order.remove(pos) {
                    inner.order.push_back(item);
                }
            }
            return (html, true);
        }

        let html = page.render();
        if inner.entries.len() >= MAX_CACHED_PAGES {
            if let Some(oldest) = inner.order.pop_front() {
                inner.entries.remove(&oldest);
            }
        }
        inner.order.push_back(page.clone());
        inner.entries.insert(page.clone(), html.clone());
        (html, false)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .map(|inner| inner.entries.len())
            .unwrap_or(0)
    }
}

fn truncate_field(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= MAX_FIELD_CHARS {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(MAX_FIELD_CHARS).collect();
    out.push('…');
    out
}

/// Escapa texto no confiable antes de insertarlo en HTML.
fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Sustituye marcadores `{{CLAVE}}` en una sola pasada.
///
/// Una sola pasada evita que un valor recién insertado pueda interpretarse como otro marcador.
fn fill_template(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 256);
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("}}") else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let key = &after_open[..end];
        match values.iter().find(|(candidate, _)| *candidate == key) {
            Some((_, value)) => out.push_str(value),
            None => {
                out.push_str("{{");
                out.push_str(key);
                out.push_str("}}");
            }
        }
        rest = &after_open[end + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bloqueada_escapa_html() {
        let page = LocalPage::blocked(
            "https://evil.test/?q=<script>alert(1)</script>",
            "dominio <b>bloqueado</b>",
        );
        let html = page.render();
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(html.contains("&lt;b&gt;bloqueado&lt;/b&gt;"));
    }

    #[test]
    fn ida_y_vuelta_de_url_local() {
        let original = LocalPage::blocked("https://example.com/a?b=1&c=2", "prueba & test");
        let url = original.to_url();
        let parsed = LocalPage::from_url(&url).expect("debe parsear");
        assert_eq!(parsed, original);
    }

    #[test]
    fn campos_demasiado_largos_se_recortan() {
        let largo = "x".repeat(2000);
        let page = LocalPage::blocked(&largo, &largo);
        match page {
            LocalPage::Blocked { attempted, reason } => {
                assert_eq!(attempted.chars().count(), MAX_FIELD_CHARS + 1);
                assert_eq!(reason.chars().count(), MAX_FIELD_CHARS + 1);
            }
            LocalPage::Home => panic!("debería ser Blocked"),
        }
    }

    #[test]
    fn cache_acotada_y_con_aciertos() {
        let cache = PageCache::new();
        let page = LocalPage::Home;
        let (first, hit_first) = cache.get_or_render(&page);
        let (second, hit_second) = cache.get_or_render(&page);
        assert!(!hit_first);
        assert!(hit_second);
        assert_eq!(first, second);
        assert_eq!(cache.len(), 1);
    }
}
