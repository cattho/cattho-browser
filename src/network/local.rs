//! Eslabón 1: filtra protocolos locales `cattho://` y esquemas permitidos.
//!
//! No "sirve" el HTML todavía: valida la página local, la marca en `Request::local_page`
//! y deja que la cadena siga hasta `CacheHandler`. Si el esquema no es `cattho`, `http`
//! o `https`, corta la cadena con un bloqueo (así se impide `file:`, `javascript:`, etc.).

use crate::pages::LocalPage;

use super::{BlockReason, Flow, Handler, Request, Verdict};

pub struct LocalProtocolHandler;

impl Handler for LocalProtocolHandler {
    fn handle(&self, request: Request) -> Flow {
        match request.url.scheme() {
            "cattho" => match LocalPage::from_url(&request.url) {
                Some(page) => {
                    // Guardamos la URL canónica y la página reconocida; sigue a CacheHandler.
                    let url = page.to_url();
                    Flow::Next(Request {
                        url,
                        local_page: Some(page),
                    })
                }
                None => Flow::Done(Verdict::Blocked {
                    attempted_url: request.url.to_string(),
                    reason: BlockReason::InvalidLocalPage,
                }),
            },
            "http" | "https" => Flow::Next(request),
            other => Flow::Done(Verdict::Blocked {
                attempted_url: request.url.to_string(),
                reason: BlockReason::UnsupportedScheme(other.to_string()),
            }),
        }
    }
}
