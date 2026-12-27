//! Marcadores: modelo, persistencia JSON e importación de HTML estilo Netscape
//! (el formato que exportan Chrome, Edge, Firefox y Opera).
//!
//! Todo es deliberadamente pequeño y sin dependencias externas: un vector de marcadores
//! (`title`, `url`) y un parser de `<A HREF="...">...</A>` en una sola pasada.

use std::path::Path;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::storage;

/// Límite de marcadores guardados para proteger equipos de bajos recursos.
pub const MAX_BOOKMARKS: usize = 2000;
/// Tamaño máximo del HTML de importación (la UI también lo comprueba antes de leerlo).
pub const MAX_IMPORT_BYTES: usize = 8 * 1024 * 1024;
/// Longitud máxima visible del título de un marcador.
const MAX_TITLE_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

impl Bookmark {
    /// Valida y normaliza un marcador: solo http(s), título razonable y URL canónica.
    pub fn new(title: &str, raw_url: &str) -> Option<Self> {
        let parsed = Url::parse(raw_url.trim()).ok()?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return None;
        }
        let url = parsed.to_string();
        let title = clean_title(title);
        let title = if title.is_empty() {
            default_title(&parsed)
        } else {
            title
        };
        Some(Self { title, url })
    }
}

/// Resultado de una importación para poder informar al usuario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportSummary {
    pub added: usize,
    pub duplicates: usize,
    pub invalid: usize,
    pub limited: usize,
}

impl ImportSummary {
    pub fn skipped(&self) -> usize {
        self.duplicates + self.invalid + self.limited
    }
}

pub fn load(path: &Path) -> Vec<Bookmark> {
    let raw: Option<Vec<Bookmark>> = storage::load_json(path);
    let mut out = Vec::new();
    for item in raw.unwrap_or_default() {
        let Some(bookmark) = Bookmark::new(&item.title, &item.url) else {
            continue;
        };
        if out.len() >= MAX_BOOKMARKS {
            break;
        }
        if out
            .iter()
            .any(|existing: &Bookmark| existing.url == bookmark.url)
        {
            continue;
        }
        out.push(bookmark);
    }
    out
}

pub fn save(path: &Path, bookmarks: &[Bookmark]) -> std::io::Result<()> {
    storage::save_json(path, &bookmarks)
}

/// Añade un marcador si su URL no existe ya. Devuelve `true` si lo añadió.
pub fn add_unique(bookmarks: &mut Vec<Bookmark>, bookmark: Bookmark) -> bool {
    if bookmarks.len() >= MAX_BOOKMARKS {
        return false;
    }
    if bookmarks
        .iter()
        .any(|existing| existing.url == bookmark.url)
    {
        return false;
    }
    bookmarks.push(bookmark);
    true
}

/// Fusiona los marcadores de un HTML exportado sin duplicar URLs existentes.
pub fn import_html(bookmarks: &mut Vec<Bookmark>, html: &str) -> ImportSummary {
    let (parsed, invalid) = parse_netscape_html_counted(html);
    let mut summary = ImportSummary {
        invalid,
        ..ImportSummary::default()
    };

    for bookmark in parsed {
        if bookmarks.len() >= MAX_BOOKMARKS {
            summary.limited += 1;
            continue;
        }
        if bookmarks
            .iter()
            .any(|existing| existing.url == bookmark.url)
        {
            summary.duplicates += 1;
            continue;
        }
        bookmarks.push(bookmark);
        summary.added += 1;
    }
    summary
}

/// Extrae los enlaces `<A HREF="...">Título</A>` de un archivo de marcadores HTML.
///
/// No es un parser HTML completo: ignora etiquetas y se centra en los enlaces, que es lo
/// único relevante para Cattho. Los esquemas distintos de http(s) se descartan.
/// Devuelve también cuántos enlaces con `href` tenían un esquema no permitido, para
/// informar en el resumen de importación.
fn parse_netscape_html_counted(html: &str) -> (Vec<Bookmark>, usize) {
    let mut out: Vec<Bookmark> = Vec::new();
    let mut invalid = 0usize;
    let mut pos = 0usize;

    while let Some(rel_start) = find_ascii_ci(html, "<a", pos) {
        let after_a = rel_start + 2;
        let Some(next_byte) = html.as_bytes().get(after_a).copied() else {
            break;
        };
        // Evita falsos positivos como `<abbr>` o `<article>`.
        if !(next_byte.is_ascii_whitespace() || next_byte == b'>' || next_byte == b'/') {
            pos = after_a;
            continue;
        }

        let Some(tag_rel_end) = find_tag_end(html, rel_start) else {
            break;
        };
        let tag = &html[rel_start..tag_rel_end];
        let Some(href) = extract_attribute(tag, "href") else {
            pos = tag_rel_end + 1;
            continue;
        };
        let href = decode_html_entities(&href);
        let Some(close_rel) = find_ascii_ci(html, "</a", tag_rel_end + 1) else {
            break;
        };
        let title_raw = &html[tag_rel_end + 1..close_rel];
        let title = decode_html_entities(&strip_tags(title_raw));
        let title = collapse_whitespace(&title);

        match Bookmark::new(&title, &href) {
            Some(bookmark) => {
                if out.len() >= MAX_BOOKMARKS {
                    break;
                }
                if !out.iter().any(|existing| existing.url == bookmark.url) {
                    out.push(bookmark);
                }
            }
            None => invalid += 1,
        }

        pos = close_rel + 3;
    }

    (out, invalid)
}

fn clean_title(raw: &str) -> String {
    let collapsed = collapse_whitespace(raw);
    if collapsed.chars().count() <= MAX_TITLE_CHARS {
        return collapsed;
    }
    let mut out: String = collapsed.chars().take(MAX_TITLE_CHARS).collect();
    out.push('…');
    out
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn default_title(url: &Url) -> String {
    if let Some(host) = url.host_str() {
        return host.strip_prefix("www.").unwrap_or(host).to_string();
    }
    url.to_string()
}

/// Búsqueda insensible a mayúsculas solo para ASCII, sin asignar memoria.
fn find_ascii_ci(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || from >= h.len() || n.len() > h.len() - from {
        return None;
    }
    let mut i = from;
    while i + n.len() <= h.len() {
        if h[i..i + n.len()].eq_ignore_ascii_case(n) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Devuelve el índice del `>` que cierra la etiqueta que empieza en `start`,
/// respetando valores entre comillas.
fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

/// Extrae el valor de un atributo de una etiqueta (con o sin comillas).
fn extract_attribute(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'<') {
            i += 1;
        }
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'=' | b'>' | b'/')
        {
            i += 1;
        }
        if start == i {
            i = i.saturating_add(1);
            continue;
        }
        let attr_name = &tag[start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let value = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let value_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let value = &tag[value_start..i];
            if i < bytes.len() {
                i += 1;
            }
            value
        } else {
            let value_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                i += 1;
            }
            &tag[value_start..i]
        };
        if attr_name.eq_ignore_ascii_case(name) && !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Decodifica las entidades HTML más habituales (nombradas y numéricas).
fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let Some(end) = after.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            // Entidades latin-1 habituales en exportaciones antiguas.
            "aacute" => Some('á'),
            "Aacute" => Some('Á'),
            "eacute" => Some('é'),
            "Eacute" => Some('É'),
            "iacute" => Some('í'),
            "Iacute" => Some('Í'),
            "oacute" => Some('ó'),
            "Oacute" => Some('Ó'),
            "uacute" => Some('ú'),
            "Uacute" => Some('Ú'),
            "ntilde" => Some('ñ'),
            "Ntilde" => Some('Ñ'),
            "uuml" => Some('ü'),
            "Uuml" => Some('Ü'),
            "iexcl" => Some('¡'),
            "iquest" => Some('¿'),
            "laquo" => Some('«'),
            "raquo" => Some('»'),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "hellip" => Some('…'),
            "copy" => Some('©'),
            "reg" => Some('®'),
            "trade" => Some('™'),
            "euro" => Some('€'),
            _ => decode_numeric_entity(entity),
        };
        match decoded {
            Some(ch) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_numeric_entity(entity: &str) -> Option<char> {
    let digits = entity.strip_prefix('#')?;
    let code = if let Some(hex) = digits.strip_prefix(['x', 'X']) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        digits.parse::<u32>().ok()?
    };
    char::from_u32(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_netscape_html(html: &str) -> Vec<Bookmark> {
        parse_netscape_html_counted(html).0
    }

    const SAMPLE: &str = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DL><p>
    <DT><H3 ADD_DATE="1">Barra de marcadores</H3>
    <DL><p>
        <DT><A HREF="https://example.com/a?x=1&amp;y=2" ADD_DATE="1">Ejemplo &amp; m&aacute;s</A>
        <DT><A HREF="https://rust-lang.org/" ICON="data:image/png;base64,abc">Rust &lt;3</A>
        <DT><A HREF="javascript:alert(1)">No permitido</A>
        <DT><A HREF="https://example.com/a?x=1&amp;y=2">Duplicado</A>
        <DT><A HREF='https://www.mozilla.org/'>Mozilla</A>
    </DL><p>
</DL><p>"#;

    #[test]
    fn parsea_html_de_marcadores_y_descarta_esquemas_inseguros() {
        let parsed = parse_netscape_html(SAMPLE);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].title, "Ejemplo & más");
        assert_eq!(parsed[0].url, "https://example.com/a?x=1&y=2");
        assert_eq!(parsed[1].title, "Rust <3");
        assert_eq!(parsed[2].title, "Mozilla");
    }

    #[test]
    fn importar_no_duplica_y_limita() {
        let mut bookmarks =
            vec![Bookmark::new("Existente", "https://example.com/a?x=1&y=2").unwrap()];
        let summary = import_html(&mut bookmarks, SAMPLE);
        assert_eq!(summary.added, 2);
        assert_eq!(summary.duplicates, 1);
        assert_eq!(summary.invalid, 1);
        assert_eq!(bookmarks.len(), 3);
    }

    #[test]
    fn importar_en_lista_vacia_incluye_validos_y_cuenta_invalidos() {
        let mut bookmarks = Vec::new();
        let summary = import_html(&mut bookmarks, SAMPLE);
        assert_eq!(summary.added, 3);
        assert_eq!(summary.duplicates, 0);
        assert_eq!(summary.invalid, 1);
    }

    #[test]
    fn marcador_invalido_se_rechaza_y_titulo_vacio_usa_host() {
        assert!(Bookmark::new("x", "javascript:alert(1)").is_none());
        assert!(Bookmark::new("x", "file:///etc/passwd").is_none());
        let bookmark = Bookmark::new("   ", "https://www.example.com/").unwrap();
        assert_eq!(bookmark.title, "example.com");
    }

    #[test]
    fn decodifica_entidades_numericas() {
        assert_eq!(decode_html_entities("A &#38; B &#x26; C"), "A & B & C");
        assert_eq!(decode_html_entities("&desconocida;"), "&desconocida;");
    }

    #[test]
    fn guarda_y_carga_marcadores() {
        let dir =
            std::env::temp_dir().join(format!("cattho-bookmarks-test-{}", std::process::id()));
        let path = dir.join("bookmarks.json");
        let bookmarks = vec![Bookmark::new("Cattho", "https://example.com/").unwrap()];
        save(&path, &bookmarks).expect("debe guardar");
        assert_eq!(load(&path), bookmarks);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
