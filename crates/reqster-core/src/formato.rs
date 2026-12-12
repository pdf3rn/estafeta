//! Dar formato a un cuerpo JSON sin cambiar el orden de las claves ni la
//! forma de los números, y respetando las variables `{{nombre}}` escritas
//! fuera de comillas (por ejemplo `"id": {{id}}`).

/// Devuelve el JSON con sangría de dos espacios, o un mensaje que dice en
/// qué línea y columna está el error.
pub fn pretty_json(src: &str) -> Result<String, String> {
    if src.trim().is_empty() {
        return Err("El cuerpo está vacío.".into());
    }
    validate(src)?;
    Ok(reindent(src))
}

/// Revisa que sea JSON válido, tomando cada variable suelta como un valor.
fn validate(src: &str) -> Result<(), String> {
    let mut probe = String::with_capacity(src.len());
    let mut chars = src.char_indices().peekable();
    let mut in_str = false;
    let mut escaped = false;
    while let Some((i, c)) = chars.next() {
        if in_str {
            probe.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        if c == '"' {
            in_str = true;
            probe.push(c);
        } else if c == '{' && src[i..].starts_with("{{") {
            if let Some(end) = src[i + 2..].find("}}") {
                // Mismo largo que la variable, para que la columna del error sirva.
                let len = end + 4;
                probe.push('0');
                for _ in 1..len {
                    probe.push(' ');
                }
                let stop = i + len;
                while let Some(&(j, _)) = chars.peek() {
                    if j >= stop {
                        break;
                    }
                    chars.next();
                }
            } else {
                probe.push(c);
            }
        } else {
            probe.push(c);
        }
    }
    match serde_json::from_str::<serde::de::IgnoredAny>(&probe) {
        Ok(_) => Ok(()),
        Err(e) => {
            let why = if after_comma(&probe, e.line(), e.column()) && !e.is_eof() {
                "sobra una coma antes de cerrar".to_string()
            } else {
                describe(&e)
            };
            Err(format!("No es JSON válido (línea {}, columna {}): {why}", e.line(), e.column()))
        }
    }
}

/// Si lo último antes del error (sin contar espacios) es una coma.
fn after_comma(text: &str, line: usize, column: usize) -> bool {
    let mut offset = 0;
    for (n, l) in text.split_inclusive('\n').enumerate() {
        if n + 1 == line {
            let col = column.saturating_sub(1).min(l.len());
            let mut cut = offset + col;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            return text[..cut].trim_end().ends_with(',');
        }
        offset += l.len();
    }
    false
}

fn describe(e: &serde_json::Error) -> String {
    let msg = e.to_string();
    let base = msg.split(" at line").next().unwrap_or(&msg);
    match base {
        b if b.starts_with("trailing comma") => "sobra una coma".into(),
        b if b.starts_with("expected `,` or `}`") => "falta una coma o una llave de cierre".into(),
        b if b.starts_with("expected `,` or `]`") => "falta una coma o un corchete de cierre".into(),
        b if b.starts_with("expected `:`") => "falta los dos puntos después de la clave".into(),
        b if b.starts_with("key must be a string") => "las claves van entre comillas dobles".into(),
        b if b.starts_with("EOF while parsing") => "el texto termina antes de cerrar todo".into(),
        b if b.starts_with("trailing characters") => "hay texto de más al final".into(),
        b if b.starts_with("expected value") => "se esperaba un valor".into(),
        b if b.starts_with("control character") => "hay un salto de línea dentro de un texto".into(),
        b => b.to_string(),
    }
}

fn reindent(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + src.len() / 4);
    let mut depth: usize = 0;
    let mut chars = src.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push('"');
                let mut escaped = false;
                for d in chars.by_ref() {
                    out.push(d);
                    if escaped {
                        escaped = false;
                    } else if d == '\\' {
                        escaped = true;
                    } else if d == '"' {
                        break;
                    }
                }
            }
            '{' if chars.peek() == Some(&'{') => {
                // Variable suelta: se copia tal cual.
                out.push('{');
                let mut prev = '{';
                for d in chars.by_ref() {
                    out.push(d);
                    if prev == '}' && d == '}' {
                        break;
                    }
                    prev = d;
                }
            }
            '{' | '[' => {
                out.push(c);
                let close = if c == '{' { '}' } else { ']' };
                while chars.peek().is_some_and(|d| d.is_whitespace()) {
                    chars.next();
                }
                if chars.peek() == Some(&close) {
                    chars.next();
                    out.push(close);
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(',');
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_numbers_and_variables() {
        let src = r#"{"z":1.50,"a":[1,2,{}],"id":{{id}},"t":"a, b: {c}","e":[ ]}"#;
        let out = pretty_json(src).unwrap();
        assert_eq!(
            out,
            "{\n  \"z\": 1.50,\n  \"a\": [\n    1,\n    2,\n    {}\n  ],\n  \"id\": {{id}},\n  \"t\": \"a, b: {c}\",\n  \"e\": []\n}"
        );
        // Darle formato dos veces no cambia nada.
        assert_eq!(pretty_json(&out).unwrap(), out);
    }

    #[test]
    fn explains_errors() {
        let e = pretty_json("{\n  \"a\": 1,\n}").unwrap_err();
        assert!(e.contains("línea 3"), "{e}");
        assert!(e.contains("sobra una coma"), "{e}");
        assert!(pretty_json("   ").is_err());
        assert!(pretty_json("{\"a\" 1}").unwrap_err().contains("dos puntos"));
    }
}
