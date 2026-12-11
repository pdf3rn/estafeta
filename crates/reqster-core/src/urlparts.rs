//! Separar y unir la query string de una URL tal como la escribe el usuario
//! (sin decodificar, para que `{{variables}}` y valores sigan intactos).

use crate::model::KeyValue;

/// Devuelve (url sin query, params). El fragmento `#...` queda en la base.
pub fn split_query(url: &str) -> (String, Vec<KeyValue>) {
    let (no_frag, frag) = match url.find('#') {
        Some(i) => (&url[..i], &url[i..]),
        None => (url, ""),
    };
    match no_frag.find('?') {
        None => (url.to_string(), Vec::new()),
        Some(i) => {
            let base = format!("{}{}", &no_frag[..i], frag);
            let query = &no_frag[i + 1..];
            let params = query
                .split('&')
                .filter(|s| !s.is_empty())
                .map(|pair| match pair.find('=') {
                    Some(eq) => KeyValue::new(&pair[..eq], &pair[eq + 1..]),
                    None => KeyValue::new(pair, ""),
                })
                .collect();
            (base, params)
        }
    }
}

/// Une la base con los params activos.
pub fn join_query(base: &str, params: &[KeyValue]) -> String {
    let (no_frag, frag) = match base.find('#') {
        Some(i) => (&base[..i], &base[i..]),
        None => (base, ""),
    };
    let q: Vec<String> = params
        .iter()
        .filter(|p| p.enabled && !(p.key.is_empty() && p.value.is_empty()))
        .map(|p| {
            if p.value.is_empty() && !p.key.is_empty() {
                p.key.clone()
            } else {
                format!("{}={}", p.key, p.value)
            }
        })
        .collect();
    if q.is_empty() {
        format!("{no_frag}{frag}")
    } else {
        format!("{no_frag}?{}{frag}", q.join("&"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let (b, p) = split_query("https://x.io/a?b=1&c={{v}}&flag#top");
        assert_eq!(b, "https://x.io/a#top");
        assert_eq!(p.len(), 3);
        assert_eq!(p[1].value, "{{v}}");
        assert_eq!(join_query(&b, &p), "https://x.io/a?b=1&c={{v}}&flag#top");
    }

    #[test]
    fn no_query() {
        let (b, p) = split_query("https://x.io");
        assert_eq!(b, "https://x.io");
        assert!(p.is_empty());
    }
}
