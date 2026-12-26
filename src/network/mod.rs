//! Capa de red de Cattho: una cadena de responsabilidad para navegaciones de nivel superior.
//!
//! Orden de la cadena:
//! 1. `LocalProtocolHandler`  -> reconoce `cattho://...` (lista blanca) y rechaza esquemas no permitidos.
//! 2. `TrackerBlockHandler`   -> bloquea hosts de rastreo/anuncios usando un `HashSet`.
//! 3. `CacheHandler`          -> para páginas locales, sirve desde la caché en memoria; para
//!    http(s) no hay caché propia y pasa al siguiente eslabón.
//! 4. `NetworkHandler`        -> autoriza http/https; el WebView nativo hace la petición real
//!    (y aplica su propio caché HTTP, TLS, cookies, etc.).
//!
//! Alcance importante: `wry` solo permite interceptar navegaciones de nivel superior y
//! protocolos custom. Los subrecursos (imágenes/scripts/iframes) los pide el motor WebView
//! directamente a la red, sin pasar por esta cadena.

pub mod blocker;
pub mod cache;
pub mod input;
pub mod local;
pub mod remote;

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use url::Url;

use crate::pages::{LocalPage, PageCache};
use blocker::TrackerBlockHandler;
use cache::CacheHandler;
use local::LocalProtocolHandler;
use remote::NetworkHandler;

/// Petición que viaja por la cadena.
#[derive(Debug)]
pub struct Request {
    pub url: Url,
    /// `Some` si el primer eslabón ya la identificó como página local de Cattho.
    pub local_page: Option<LocalPage>,
}

impl Request {
    pub fn new(url: Url) -> Self {
        Self {
            url,
            local_page: None,
        }
    }
}

/// Resultado de un eslabón: o la pasa al siguiente, o termina la cadena con un veredicto.
pub enum Flow {
    Next(Request),
    Done(Verdict),
}

/// Decisión final de la cadena de red.
#[derive(Debug, Clone)]
pub enum Verdict {
    /// Cargar una página local servida por Rust (el HTML ya quedó en `PageCache`).
    ServeLocal { url: Url },
    /// Permitir que el WebView nativo navegue a la URL http(s).
    AllowNetwork { url: Url },
    /// No navegar; mostrar la página local de bloqueo con el motivo.
    Blocked {
        attempted_url: String,
        reason: BlockReason,
    },
}

/// Motivo de bloqueo, en un formato que la UI puede mostrar tal cual.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockReason {
    TrackerDomain(String),
    UnsupportedScheme(String),
    InvalidLocalPage,
    InvalidUrl,
    Unhandled,
}

impl BlockReason {
    pub fn message(&self) -> String {
        match self {
            Self::TrackerDomain(domain) => format!(
                "Dominio de rastreo o publicidad bloqueado por la lista local: {domain}"
            ),
            Self::UnsupportedScheme(scheme) => {
                format!("Protocolo no permitido por Cattho: {scheme}:")
            }
            Self::InvalidLocalPage => {
                "Página local de Cattho no reconocida. Usa cattho://home.".to_string()
            }
            Self::InvalidUrl => "La URL no es válida.".to_string(),
            Self::Unhandled => "La cadena de red no pudo procesar la solicitud.".to_string(),
        }
    }
}

impl fmt::Display for BlockReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

/// Contrato de cada eslabón de la cadena.
///
/// `Send + Sync` permite compartir la cadena (dentro de un `Arc`) con los callbacks de `wry`.
pub trait Handler: Send + Sync {
    fn handle(&self, request: Request) -> Flow;
}

/// Cadena de responsabilidad completa, construida una sola vez al arrancar.
pub struct NetworkPipeline {
    handlers: Vec<Box<dyn Handler>>,
}

impl NetworkPipeline {
    pub fn new(blocklist: HashSet<String>, page_cache: Arc<PageCache>) -> Self {
        let handlers: Vec<Box<dyn Handler>> = vec![
            Box::new(LocalProtocolHandler),
            Box::new(TrackerBlockHandler::new(blocklist)),
            Box::new(CacheHandler::new(page_cache)),
            Box::new(NetworkHandler),
        ];
        Self { handlers }
    }

    /// Evalúa una URL y devuelve el veredicto del primer eslabón que la maneja.
    pub fn evaluate(&self, raw_url: &str) -> Verdict {
        let url = match Url::parse(raw_url) {
            Ok(url) => url,
            Err(_) => {
                return Verdict::Blocked {
                    attempted_url: raw_url.to_string(),
                    reason: BlockReason::InvalidUrl,
                }
            }
        };

        let mut request = Request::new(url);
        for handler in &self.handlers {
            match handler.handle(request) {
                Flow::Next(next) => request = next,
                Flow::Done(verdict) => return verdict,
            }
        }

        // `NetworkHandler` siempre devuelve `Flow::Done`, así que esto solo se alcanzaría
        // si en el futuro alguien agrega un eslabón que no termina la cadena.
        Verdict::Blocked {
            attempted_url: request.url.to_string(),
            reason: BlockReason::Unhandled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipeline() -> NetworkPipeline {
        NetworkPipeline::new(
            blocker::default_blocklist(),
            Arc::new(PageCache::new()),
        )
    }

    #[test]
    fn permite_http_y_https() {
        let pipeline = pipeline();
        assert!(matches!(
            pipeline.evaluate("https://example.com/"),
            Verdict::AllowNetwork { .. }
        ));
        assert!(matches!(
            pipeline.evaluate("http://localhost:3000/"),
            Verdict::AllowNetwork { .. }
        ));
    }

    #[test]
    fn resuelve_paginas_locales_y_usa_la_cache() {
        let cache = Arc::new(PageCache::new());
        let pipeline = NetworkPipeline::new(
            blocker::default_blocklist(),
            Arc::clone(&cache),
        );
        assert!(matches!(
            pipeline.evaluate("cattho://home"),
            Verdict::ServeLocal { .. }
        ));
        assert_eq!(cache.len(), 1);
        // La segunda evaluación también pasa por `CacheHandler` y reutiliza la entrada.
        assert!(matches!(
            pipeline.evaluate("cattho://home"),
            Verdict::ServeLocal { .. }
        ));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn bloquea_trackers_esquemas_y_paginas_locales_desconocidas() {
        let pipeline = pipeline();
        assert!(matches!(
            pipeline.evaluate("https://ad.doubleclick.net/pixel"),
            Verdict::Blocked {
                reason: BlockReason::TrackerDomain(_),
                ..
            }
        ));
        assert!(matches!(
            pipeline.evaluate("javascript:alert(1)"),
            Verdict::Blocked {
                reason: BlockReason::UnsupportedScheme(_),
                ..
            }
        ));
        assert!(matches!(
            pipeline.evaluate("cattho://ajena"),
            Verdict::Blocked {
                reason: BlockReason::InvalidLocalPage,
                ..
            }
        ));
    }
}
