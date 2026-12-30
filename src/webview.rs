//! Construcción de las dos clases de WebView de Cattho.
//!
//! 1. Barra de UI (`build_toolbar`): persistente durante toda la sesión.
//!    - Solo puede navegar dentro de `cattho://ui/...`.
//!    - Es la única WebView con IPC (`window.ipc.postMessage`).
//!    - Nunca abre ventanas nuevas.
//!
//! 2. Contenido (`build_content`): una por pestaña activa; se destruye al dormir la pestaña.
//!    - Tiene un canal IPC mínimo y filtrado: solo acepta dos mensajes fijos del monitor de
//!      medios (`cattho:media:0/1`) para saber si la pestaña está reproduciendo audio/video.
//!    - Su `navigation_handler` consulta la cadena de red antes de permitir una navegación.
//!    - Los callbacks no tocan la app: envían `UserEvent` al event loop con `tab_id` + `view_id`.
//!
//! Los callbacks se registran al crear la WebView, por eso capturan `Arc<NetworkPipeline>`,
//! `Arc<PageCache>` y un clon de `EventLoopProxy`. Nada de esto bloquea: el event loop de tao
//! procesa los eventos en el hilo principal.

use std::sync::Arc;

use tao::event_loop::EventLoopProxy;
use tao::window::Window;
use wry::{NewWindowResponse, PageLoadEvent, Rect, WebView, WebViewBuilder, RGBA};

use crate::events::{LoadPhase, UserEvent, ViewId};
use crate::network::{NetworkPipeline, Verdict};
use crate::pages::PageCache;
use crate::platform::{self, Layer};
use crate::protocol::{is_ui_url, serve_local_page, serve_ui_asset, UI_URL};
use crate::tabs::TabId;

/// Fondo oscuro de la carcasa (`--bg` en `ui/styles.css` y `templates/home.html`).
/// Se aplica al control WebView nativo para que no muestre su blanco por defecto
/// mientras el HTML/CSS aún no ha pintado (parpadeo blanco al arrancar o al abrir pestañas).
pub const BACKGROUND_COLOR: RGBA = (0x11, 0x13, 0x18, 0xff);

/// Script mínimo inyectado en cada documento de contenido.
///
/// Escucha (en fase de captura, porque los eventos de `<video>`/`<audio>` no burbujean) los
/// cambios de reproducción y avisa a Rust con uno de dos mensajes fijos. No lee ni envía datos
/// de la página. Se ejecuta una sola vez por documento y solo en el marco principal.
const MEDIA_MONITOR_SCRIPT: &str = r#"
(function () {
  try {
    if (window.top !== window) return;
  } catch (_) {
    return;
  }
  if (!window.ipc) return;

  var last = null;
  function isPlaying() {
    var media = document.querySelectorAll("video, audio");
    for (var i = 0; i < media.length; i++) {
      var item = media[i];
      // "Reproduciendo" es la intención de reproducir: una pausa por buffering
      // (waiting) no debe contar como pausa definitiva.
      if (!item.paused && !item.ended) return true;
    }
    return false;
  }
  function report() {
    var playing = isPlaying();
    if (playing === last) return;
    last = playing;
    try {
      window.ipc.postMessage(playing ? "cattho:media:1" : "cattho:media:0");
    } catch (_) {}
  }
  var events = [
    "play", "playing", "pause", "ended", "emptied", "abort",
    "waiting", "canplay", "loadeddata", "seeking", "seeked"
  ];
  for (var i = 0; i < events.length; i++) {
    document.addEventListener(events[i], report, true);
  }
  document.addEventListener("DOMContentLoaded", report);
  window.addEventListener("load", report);
  window.addEventListener("pagehide", function () { last = null; });
  report();
})();
"#;

/// Crea la WebView de la barra superior (pestañas + navegación).
pub fn build_toolbar(
    window: &Window,
    layer: &Layer,
    bounds: Rect,
    proxy: EventLoopProxy<UserEvent>,
) -> wry::Result<WebView> {
    let ipc_proxy = proxy;

    let builder = WebViewBuilder::new()
        .with_bounds(bounds)
        .with_background_color(BACKGROUND_COLOR)
        // La barra solo sirve sus tres assets embebidos; nunca páginas de contenido.
        .with_custom_protocol("cattho".into(), |_webview_id, request| {
            serve_ui_asset(request.uri().path())
        })
        // Único puente JS -> Rust de toda la aplicación.
        .with_ipc_handler(move |request| {
            let _ = ipc_proxy.send_event(UserEvent::UiMessage(request.body().clone()));
        })
        // La barra no puede salir de su propia UI aunque una inyección lo intentara.
        .with_navigation_handler(|url| is_ui_url(&url))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_url(UI_URL);

    platform::build_webview(builder, window, layer)
}

/// Crea la WebView de contenido de una pestaña activa.
///
/// `initial_url` debe ser una URL ya validada por la cadena de red (remota o local canónica).
/// Se usa `with_url` (y no `load_url`) porque en Windows wry aplica ahí su workaround de
/// protocolos custom (`cattho://...` -> `http://cattho....`), imprescindible para las páginas locales.
#[allow(clippy::too_many_arguments)]
pub fn build_content(
    window: &Window,
    layer: &Layer,
    bounds: Rect,
    tab_id: TabId,
    view_id: ViewId,
    initial_url: &str,
    proxy: EventLoopProxy<UserEvent>,
    page_cache: Arc<PageCache>,
    pipeline: Arc<NetworkPipeline>,
) -> wry::Result<WebView> {
    let page_cache_for_protocol = Arc::clone(&page_cache);
    let navigation_proxy = proxy.clone();
    let navigation_pipeline = Arc::clone(&pipeline);
    let title_proxy = proxy.clone();
    let load_proxy = proxy.clone();
    let media_proxy = proxy.clone();
    let new_window_proxy = proxy;

    let builder = WebViewBuilder::new()
        .with_bounds(bounds)
        .with_background_color(BACKGROUND_COLOR)
        // Protocolo local de contenido: solo home/blocked, nunca los assets de la UI.
        .with_custom_protocol("cattho".into(), move |_webview_id, request| {
            let uri = request.uri().to_string();
            serve_local_page(&uri, &page_cache_for_protocol)
        })
        // Toda navegación de nivel superior pasa por la cadena de responsabilidad.
        .with_navigation_handler(move |url| {
            if url.is_empty() || url == "about:blank" {
                return true;
            }
            match navigation_pipeline.evaluate(&url) {
                // Remota permitida, o página local válida: el motor puede cargarla.
                // Las páginas locales se dejan pasar para no reconstruir en bucle:
                // en Windows ya llegan aquí como `http://cattho.home/` y el protocolo
                // custom las sirve; en Linux llegan como `cattho://home`.
                Verdict::AllowNetwork { .. } | Verdict::ServeLocal { .. } => true,
                // Bloqueada: cancelamos la navegación y pedimos a la app que reconstruya
                // esta pestaña mostrando la página local de bloqueo.
                Verdict::Blocked {
                    attempted_url,
                    reason,
                } => {
                    let _ = navigation_proxy.send_event(UserEvent::Blocked {
                        tab_id,
                        view_id,
                        attempted_url,
                        reason: reason.message(),
                    });
                    false
                }
            }
        })
        .with_document_title_changed_handler(move |title| {
            let title = title.trim().to_string();
            if !title.is_empty() {
                let _ = title_proxy.send_event(UserEvent::PageTitle {
                    tab_id,
                    view_id,
                    title,
                });
            }
        })
        .with_on_page_load_handler(move |event, url| {
            let phase = match event {
                PageLoadEvent::Started => LoadPhase::Started,
                PageLoadEvent::Finished => LoadPhase::Finished,
            };
            let _ = load_proxy.send_event(UserEvent::PageLoad {
                tab_id,
                view_id,
                phase,
                url,
            });
        })
        // `target="_blank"` y `window.open` no abren ventanas del sistema:
        // se rechaza la ventana nativa y la app abre una pestaña de Cattho.
        .with_new_window_req_handler(move |url, _features| {
            let _ = new_window_proxy.send_event(UserEvent::NewWindow {
                tab_id,
                view_id,
                url,
            });
            NewWindowResponse::Deny
        })
        // Canal IPC restringido a dos cadenas fijas del monitor de medios.
        // Cualquier otro mensaje de la página se ignora sin efectos.
        .with_ipc_handler(move |request| {
            let playing = match request.body().as_str() {
                "cattho:media:1" => true,
                "cattho:media:0" => false,
                _ => return,
            };
            let _ = media_proxy.send_event(UserEvent::MediaState {
                tab_id,
                view_id,
                playing,
            });
        })
        .with_initialization_script(MEDIA_MONITOR_SCRIPT)
        .with_url(initial_url);

    platform::build_webview(builder, window, layer)
}
