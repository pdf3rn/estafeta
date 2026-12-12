//! Edición en bloque de listas clave/valor: una línea `clave: valor` por par,
//! y `// clave: valor` para los que están desactivados.

use crate::model::KeyValue;

/// Lo que se muestra en lugar del valor de una variable secreta.
pub const HIDDEN: &str = "••••••";

/// Pasa la lista a texto, una línea por par. Los saltos de línea dentro de un
/// valor se escriben como `\n`. Las variables secretas se muestran como
/// [`HIDDEN`]; al leer el texto de vuelta conservan su valor.
pub fn to_text(kvs: &[KeyValue]) -> String {
    kvs.iter()
        .filter(|k| !(k.key.is_empty() && k.value.is_empty()))
        .map(|k| {
            let value = if k.secret && !k.value.is_empty() { HIDDEN.to_string() } else { k.value.replace('\n', "\\n") };
            let line = if value.is_empty() { format!("{}:", k.key) } else { format!("{}: {}", k.key, value) };
            if k.enabled { line } else { format!("// {line}") }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Lee el texto de vuelta. De `previous` se conservan la descripción y si la
/// variable es secreta, buscando por nombre.
pub fn from_text(text: &str, previous: &[KeyValue]) -> Vec<KeyValue> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let mut line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let mut enabled = true;
        if let Some(rest) = line.strip_prefix("//") {
            enabled = false;
            line = rest.trim_start();
        }
        let (key, value) = match line.split_once(':') {
            Some((k, v)) => (k.trim(), v.trim_start()),
            None => (line, ""),
        };
        if key.is_empty() && value.is_empty() {
            continue;
        }
        let prev = previous.iter().find(|p| p.key == key);
        let value = match prev {
            Some(p) if p.secret && value == HIDDEN => p.value.clone(),
            _ => value.replace("\\n", "\n"),
        };
        out.push(KeyValue {
            enabled,
            key: key.to_string(),
            value,
            description: prev.map(|p| p.description.clone()).unwrap_or_default(),
            secret: prev.map(|p| p.secret).unwrap_or(false),
        });
    }
    out
}

/// Avisos sobre nombres de variables que no van a funcionar como se espera.
pub fn variable_warnings(kvs: &[KeyValue]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for k in kvs.iter().filter(|k| k.enabled) {
        if k.key.trim().is_empty() {
            if !k.value.is_empty() {
                out.push("Hay un valor sin nombre de variable.".to_string());
            }
            continue;
        }
        if k.key.contains("{{") || k.key.contains("}}") {
            out.push(format!("«{}»: escribí solo el nombre, sin llaves.", k.key));
        } else if k.key != k.key.trim() {
            out.push(format!("«{}» tiene espacios al principio o al final.", k.key));
        }
        match seen.iter_mut().find(|(n, _)| *n == k.key) {
            Some((_, n)) => *n += 1,
            None => seen.push((&k.key, 1)),
        }
    }
    for (name, n) in seen.into_iter().filter(|(_, n)| *n > 1) {
        out.push(format!("«{name}» está {n} veces; se usa la última."));
    }
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_keeps_secret_and_disabled() {
        let mut token = KeyValue::new("token", "abc");
        token.secret = true;
        let mut off = KeyValue::new("debug", "1");
        off.enabled = false;
        let list = vec![KeyValue::new("base_url", "https://x.com:8443/api"), token, off, KeyValue::new("multi", "a\nb")];
        let text = to_text(&list);
        assert_eq!(text, "base_url: https://x.com:8443/api\ntoken: ••••••\n// debug: 1\nmulti: a\\nb");
        let back = from_text(&format!("{text}\n\n  nuevo  :  valor\nsolo"), &list);
        assert_eq!(&back[..4], &list[..]);
        assert_eq!((back[4].key.as_str(), back[4].value.as_str()), ("nuevo", "valor"));
        assert_eq!((back[5].key.as_str(), back[5].value.as_str()), ("solo", ""));
    }

    #[test]
    fn warns_about_names() {
        let w = variable_warnings(&[
            KeyValue::new("a", "1"),
            KeyValue::new("a", "2"),
            KeyValue::new("{{b}}", "x"),
            KeyValue::new(" c", "x"),
            KeyValue::new("", "huérfano"),
        ]);
        assert_eq!(w.len(), 4, "{w:?}");
        assert!(w.iter().any(|m| m.contains("«a» está 2 veces")));
    }
}
