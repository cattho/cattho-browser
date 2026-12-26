//! Eslabón 4 (terminal): permite la navegación http(s) por la red nativa del WebView.
//!
//! Cattho no hace la petición HTTP en Rust: solo decide que se permite y el WebView
//! (WebView2/WebKitGTK) se encarga de DNS, TLS, cookies, caché HTTP y renderizado.

use super::{BlockReason, Flow, Handler, Request, Verdict};

pub struct NetworkHandler;

impl Handler for NetworkHandler {
    fn handle(&self, request: Request) -> Flow {
        match request.url.scheme() {
            "http" | "https" if request.local_page.is_none() => {
                Flow::Done(Verdict::AllowNetwork { url: request.url })
            }
            // Si una página local llegara hasta aquí sería un error de la cadena;
            // la bloqueamos en vez de dejar que el WebView intente resolverla como red.
            _ => Flow::Done(Verdict::Blocked {
                attempted_url: request.url.to_string(),
                reason: BlockReason::Unhandled,
            }),
        }
    }
}
