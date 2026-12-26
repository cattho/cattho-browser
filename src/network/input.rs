//! Resolución de lo que el usuario escribe en la barra de direcciones.
//!
//! Convierte texto libre en una `Url` de forma predecible y sin heurísticas opacas:
//! - `https://…`, `http://…`, `cattho://…` (y otros esquemas) se respetan tal cual.
//! - `localhost`, direcciones IP y `host:puerto` locales van por `http://`.
//! - Un dominio con punto (`example.com`, `example.com:8080/a`) va por `https://`.
//! - Cualquier otra cosa es una búsqueda en DuckDuckGo.
//!
//! `http`/`https`/`cattho` no se validan aquí: eso es responsabilidad de la cadena de red.

use std::net::{Ipv4Addr, Ipv6Addr};

use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputError {
    /// El texto estaba vacío o solo tenía espacios.
    Empty,
    /// Parecía una URL con esquema, pero no se pudo parsear.
    Invalid,
}

/// Convierte el texto de la barra en una URL navegable.
pub fn resolve_input(raw: &str) -> Result<Url, InputError> {
    let input = raw.trim();
    if input.is_empty() {
        return Err(InputError::Empty);
    }

    // Varias palabras => búsqueda, aunque alguna incluya un punto ("rust 2024").
    if input.chars().any(char::is_whitespace) {
        return search(input);
    }

    // 1. Cualquier esquema con `://` se parsea tal cual. Si es `ftp://`, `file://`, etc.,
    //    la cadena de red lo bloqueará con un motivo visible en vez de buscar en la web.
    if input.contains("://") {
        return Url::parse(input).map_err(|_| InputError::Invalid);
    }

    // 2. Host local, IP o dominio (con puerto opcional), sin esquema.
    let authority = input.split(['/', '?', '#']).next().unwrap_or(input);
    match classify_authority(authority) {
        Some(AuthorityKind::Local) => {
            if let Ok(url) = Url::parse(&format!("http://{input}")) {
                return Ok(url);
            }
        }
        Some(AuthorityKind::Domain) => {
            if let Ok(url) = Url::parse(&format!("https://{input}")) {
                return Ok(url);
            }
        }
        None => {}
    }

    // 3. Esquemas sin `//` (`javascript:`, `mailto:`, `data:`, `file:`...). No se ejecutan
    //    ni se buscan: llegan al pipeline para quedar bloqueados explícitamente.
    if has_explicit_scheme(input) {
        return Url::parse(input).map_err(|_| InputError::Invalid);
    }

    // 4. Todo lo demás es una búsqueda.
    search(input)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthorityKind {
    Local,
    Domain,
}

fn classify_authority(authority: &str) -> Option<AuthorityKind> {
    let (host, _port) = split_authority(authority)?;
    if is_local_host(host) {
        return Some(AuthorityKind::Local);
    }
    if looks_like_domain(host) {
        return Some(AuthorityKind::Domain);
    }
    None
}

/// Separa `host[:puerto]`; devuelve `None` si el puerto o el IPv6 entre corchetes no son válidos.
fn split_authority(authority: &str) -> Option<(&str, Option<&str>)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let host_end = end + 2; // incluye '[' y ']'
        let host = &authority[..host_end];
        let tail = &authority[host_end..];
        if tail.is_empty() {
            return Some((host, None));
        }
        let port = tail.strip_prefix(':')?;
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return Some((host, Some(port)));
    }

    match authority.rsplit_once(':') {
        Some((host, port)) => {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some((host, Some(port)))
        }
        None => Some((authority, None)),
    }
}

fn is_local_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return inner.parse::<Ipv6Addr>().is_ok();
    }
    host.parse::<Ipv4Addr>().is_ok()
}

fn looks_like_domain(host: &str) -> bool {
    if !host.contains('.') || host.starts_with('.') || host.ends_with('.') {
        return false;
    }
    if host.split('.').any(str::is_empty) {
        return false;
    }
    !host
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '/' | '\\' | '@' | ':'))
}

/// `scheme:` al inicio, con la gramática de esquemas de RFC 3986.
fn has_explicit_scheme(input: &str) -> bool {
    let Some(colon) = input.find(':') else {
        return false;
    };
    let prefix = &input[..colon];
    let mut chars = prefix.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn search(query: &str) -> Result<Url, InputError> {
    let mut url = Url::parse("https://duckduckgo.com/").map_err(|_| InputError::Invalid)?;
    url.query_pairs_mut().append_pair("q", query);
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dominio_sin_esquema_usa_https() {
        assert_eq!(
            resolve_input("example.com").unwrap().as_str(),
            "https://example.com/"
        );
        assert_eq!(
            resolve_input("example.com:8080/a?x=1").unwrap().as_str(),
            "https://example.com:8080/a?x=1"
        );
    }

    #[test]
    fn hosts_locales_usan_http() {
        assert_eq!(
            resolve_input("localhost:3000/x").unwrap().as_str(),
            "http://localhost:3000/x"
        );
        assert_eq!(
            resolve_input("127.0.0.1:8080").unwrap().as_str(),
            "http://127.0.0.1:8080/"
        );
        assert_eq!(
            resolve_input("[::1]:3000").unwrap().as_str(),
            "http://[::1]:3000/"
        );
    }

    #[test]
    fn respeta_esquemas_explicitos() {
        assert_eq!(
            resolve_input("cattho://home").unwrap().as_str(),
            "cattho://home"
        );
        assert_eq!(
            resolve_input("https://example.com/x").unwrap().as_str(),
            "https://example.com/x"
        );
        // Los esquemas Peligrosos no se ejecutan ni se convierten en búsqueda:
        // se parsean para que el pipeline los bloquee.
        let js = resolve_input("javascript:alert(1)").unwrap();
        assert_eq!(js.scheme(), "javascript");
    }

    #[test]
    fn texto_libre_es_busqueda() {
        let url = resolve_input("rust webview nativo").unwrap();
        assert_eq!(url.host_str(), Some("duckduckgo.com"));
        let q: Vec<_> = url.query_pairs().collect();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].0, "q");
        assert_eq!(q[0].1, "rust webview nativo");

        // Un punto dentro de una frase no la convierte en URL.
        let url = resolve_input("hola mundo.com").unwrap();
        assert_eq!(url.host_str(), Some("duckduckgo.com"));
    }

    #[test]
    fn vacio_es_error_y_url_mal_formada_tambien() {
        assert_eq!(resolve_input("   "), Err(InputError::Empty));
        assert_eq!(resolve_input("http://"), Err(InputError::Invalid));
    }
}
