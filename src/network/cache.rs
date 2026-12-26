//! Eslabón 3: revisión de caché.
//!
//! - Si la petición es una página local (`LocalPage`), se resuelve con `PageCache`:
//!   acierto -> se sirve desde memoria; fallo -> se renderiza, se guarda y se sirve.
//! - Si es http(s), esta capa no tiene contenido propio que ofrecer y la pasa a
//!   `NetworkHandler`. El caché HTTP real (ETag, Cache-Control, etc.) lo gestiona el
//!   motor WebView nativo; `wry` no expone una API para consultarlo desde Rust.

use std::sync::Arc;

use crate::pages::PageCache;

use super::{Flow, Handler, Request, Verdict};

pub struct CacheHandler {
    cache: Arc<PageCache>,
}

impl CacheHandler {
    pub fn new(cache: Arc<PageCache>) -> Self {
        Self { cache }
    }
}

impl Handler for CacheHandler {
    fn handle(&self, request: Request) -> Flow {
        let Some(page) = request.local_page.clone() else {
            // Caché remoto = caché nativo del WebView. Pasamos al siguiente eslabón.
            return Flow::Next(request);
        };

        // Rellena la caché (o la consulta) para que el handler de `cattho://` la sirva después.
        // El acierto/fallo de caché no cambia la decisión: en ambos casos se sirve la página local.
        let (_html, _was_cached) = self.cache.get_or_render(&page);
        Flow::Done(Verdict::ServeLocal { url: page.to_url() })
    }
}
