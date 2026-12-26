//! Eslabón 2: bloqueo de dominios de rastreo/anuncios con un `HashSet`.
//!
//! La lista es local y estática: no se descarga nada, no hay telemetría ni actualizaciones
//! en segundo plano. Se bloquea tanto el dominio exacto como sus subdominios
//! (`doubleclick.net` cubre `ad.doubleclick.net`, pero no `notdoubleclick.net`).

use std::collections::HashSet;

use super::{BlockReason, Flow, Handler, Request, Verdict};

pub struct TrackerBlockHandler {
    domains: HashSet<String>,
}

impl TrackerBlockHandler {
    pub fn new(domains: HashSet<String>) -> Self {
        Self { domains }
    }

    /// Comprueba el host y cada sufijo padre etiqueta por etiqueta.
    pub fn is_blocked(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let mut candidate = host.as_str();
        loop {
            if self.domains.contains(candidate) {
                return true;
            }
            match candidate.split_once('.') {
                // Solo seguimos si el padre todavía parece un dominio con al menos un punto.
                Some((_, parent)) if parent.contains('.') => candidate = parent,
                _ => return false,
            }
        }
    }
}

impl Handler for TrackerBlockHandler {
    fn handle(&self, request: Request) -> Flow {
        // Las páginas locales ya fueron reconocidas por el eslabón anterior: son de confianza.
        if request.local_page.is_some() {
            return Flow::Next(request);
        }

        if let Some(host) = request.url.host_str() {
            if self.is_blocked(host) {
                let blocked_host = host.to_ascii_lowercase();
                return Flow::Done(Verdict::Blocked {
                    attempted_url: request.url.to_string(),
                    reason: BlockReason::TrackerDomain(blocked_host),
                });
            }
        }
        Flow::Next(request)
    }
}

/// Lista base de dominios de publicidad/rastreo para el MVP.
///
/// Es deliberadamente corta y conservadora: el objetivo didáctico es mostrar el `HashSet`
/// y la coincidencia por sufijo, no competir con listas comunitarias de miles de reglas.
pub fn default_blocklist() -> HashSet<String> {
    const DOMAINS: &[&str] = &[
        // Publicidad
        "doubleclick.net",
        "googlesyndication.com",
        "googleadservices.com",
        "googletagmanager.com",
        "googletagservices.com",
        "adservice.google.com",
        "2mdn.net",
        "amazon-adsystem.com",
        "adnxs.com",
        "adsrvr.org",
        "criteo.com",
        "criteo.net",
        "taboola.com",
        "outbrain.com",
        "pubmatic.com",
        "rubiconproject.com",
        "openx.net",
        "casalemedia.com",
        "advertising.com",
        "adsafeprotected.com",
        "moatads.com",
        "flashtalking.com",
        "serving-sys.com",
        // Analítica / rastreo
        "google-analytics.com",
        "analytics.google.com",
        "scorecardresearch.com",
        "quantserve.com",
        "quantcount.com",
        "chartbeat.com",
        "hotjar.com",
        "mixpanel.com",
        "segment.io",
        "segment.com",
        "fullstory.com",
        "mouseflow.com",
        "crazyegg.com",
        "clarity.ms",
        "bat.bing.com",
        "nr-data.net",
        "px.ads.linkedin.com",
        "analytics.tiktok.com",
        "tr.snapchat.com",
    ];

    DOMAINS.iter().map(|domain| (*domain).to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use url::Url;

    #[test]
    fn bloquea_dominio_y_subdominios_por_etiqueta_completa() {
        let handler = TrackerBlockHandler::new(default_blocklist());
        assert!(handler.is_blocked("doubleclick.net"));
        assert!(handler.is_blocked("ad.doubleclick.net"));
        assert!(handler.is_blocked("DOUBLECLICK.NET."));
        assert!(!handler.is_blocked("notdoubleclick.net"));
        assert!(!handler.is_blocked("doubleclick.net.evil.example"));
    }

    #[test]
    fn bloquea_navegacion_a_tracker() {
        let handler = TrackerBlockHandler::new(default_blocklist());
        let url = Url::parse("https://ad.doubleclick.net/pixel").unwrap();
        match handler.handle(Request::new(url)) {
            Flow::Done(Verdict::Blocked {
                reason: BlockReason::TrackerDomain(host),
                ..
            }) => assert_eq!(host, "ad.doubleclick.net"),
            _ => panic!("debería estar bloqueado"),
        }
    }
}
