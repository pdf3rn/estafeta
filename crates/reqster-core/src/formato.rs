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

/// Lenguaje de un texto para el resaltado de sintaxis: el nombre que usa el
/// editor ("json", "html", "javascript", "css", "yaml" o "text").
pub fn syntax_for(content_type: &str, text: &str) -> &'static str {
    let ct = content_type.to_ascii_lowercase();
    let head = text.trim_start();
    if ct.contains("json") {
        "json"
    } else if ct.contains("xml") || ct.contains("html") {
        "html"
    } else if ct.contains("javascript") || ct.contains("ecmascript") {
        "javascript"
    } else if ct.contains("css") {
        "css"
    } else if ct.contains("yaml") {
        "yaml"
    } else if (head.starts_with('{') || head.starts_with('[')) && validate(head).is_ok() {
        "json"
    } else if head.starts_with('<') {
        "html"
    } else {
        "text"
    }
}

/// Da formato a XML o HTML: una etiqueta por línea con sangría de 2
/// espacios. Un elemento con texto corto queda en una sola línea, y el
/// contenido de `script`, `style`, `pre` y `textarea` se copia tal cual. Con
/// `strict` (XML) avisa si las etiquetas no cierran bien.
pub fn pretty_markup(src: &str, strict: bool) -> Result<String, String> {
    let tokens = markup_tokens(src)?;
    let mut out = String::with_capacity(src.len() + src.len() / 4);
    let mut stack: Vec<String> = Vec::new();
    let mut i = 0;
    let line = |out: &mut String, depth: usize, text: &str| {
        if !out.is_empty() {
            out.push('\n');
        }
        for _ in 0..depth {
            out.push_str("  ");
        }
        out.push_str(text);
    };
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Text(t) => {
                let t = t.trim();
                if !t.is_empty() {
                    for l in t.lines() {
                        line(&mut out, stack.len(), l.trim());
                    }
                }
            }
            Tok::Other(t) => line(&mut out, stack.len(), t.trim()),
            Tok::Close(name, raw) => {
                if let Some(pos) = stack.iter().rposition(|n| n.eq_ignore_ascii_case(name)) {
                    if strict && pos + 1 != stack.len() {
                        return Err(format!("La etiqueta <{}> no está cerrada antes de </{name}>.", stack[stack.len() - 1]));
                    }
                    stack.truncate(pos);
                } else if strict {
                    return Err(format!("Sobra </{name}>: no hay una etiqueta abierta con ese nombre."));
                }
                line(&mut out, stack.len(), raw);
            }
            Tok::Open { name, raw, self_closing } => {
                let lname = name.to_ascii_lowercase();
                let void = !strict && VOID.contains(&lname.as_str());
                if *self_closing || void {
                    line(&mut out, stack.len(), raw);
                } else if !strict && RAW_TEXT.contains(&lname.as_str()) {
                    // contenido copiado tal cual hasta el cierre
                    line(&mut out, stack.len(), raw);
                    let mut j = i + 1;
                    let mut inner = String::new();
                    while j < tokens.len() {
                        if let Tok::Close(n, _) = &tokens[j] {
                            if n.eq_ignore_ascii_case(name) {
                                break;
                            }
                        }
                        inner.push_str(tokens[j].source());
                        j += 1;
                    }
                    if !inner.trim().is_empty() {
                        out.push_str(&inner);
                    }
                    if let Some(Tok::Close(_, close)) = tokens.get(j) {
                        if inner.contains('\n') {
                            line(&mut out, stack.len(), close);
                        } else {
                            out.push_str(close);
                        }
                    }
                    i = j + 1;
                    continue;
                } else if let (Some(Tok::Text(t)), Some(Tok::Close(n, close))) = (tokens.get(i + 1), tokens.get(i + 2)) {
                    // <a>texto corto</a> en una línea
                    let t = t.trim();
                    if n.eq_ignore_ascii_case(name) && !t.contains('\n') && t.len() <= 80 {
                        line(&mut out, stack.len(), &format!("{raw}{t}{close}"));
                        i += 3;
                        continue;
                    }
                    line(&mut out, stack.len(), raw);
                    stack.push(name.clone());
                } else if let Some(Tok::Close(n, close)) = tokens.get(i + 1) {
                    if n.eq_ignore_ascii_case(name) {
                        line(&mut out, stack.len(), &format!("{raw}{close}"));
                        i += 2;
                        continue;
                    }
                    line(&mut out, stack.len(), raw);
                    stack.push(name.clone());
                } else {
                    line(&mut out, stack.len(), raw);
                    stack.push(name.clone());
                }
            }
        }
        i += 1;
    }
    if strict {
        if let Some(open) = stack.last() {
            return Err(format!("Falta cerrar la etiqueta <{open}>."));
        }
    }
    Ok(out)
}

const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr",
];
const RAW_TEXT: [&str; 4] = ["script", "style", "pre", "textarea"];

enum Tok {
    Text(String),
    /// Comentario, CDATA, doctype o instrucción `<?...?>`.
    Other(String),
    Open { name: String, raw: String, self_closing: bool },
    Close(String, String),
}

impl Tok {
    fn source(&self) -> &str {
        match self {
            Tok::Text(t) | Tok::Other(t) => t,
            Tok::Open { raw, .. } => raw,
            Tok::Close(_, raw) => raw,
        }
    }
}

fn markup_tokens(src: &str) -> Result<Vec<Tok>, String> {
    let mut toks = Vec::new();
    let mut rest = src;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            toks.push(Tok::Text(rest.to_string()));
            break;
        };
        if lt > 0 {
            toks.push(Tok::Text(rest[..lt].to_string()));
            rest = &rest[lt..];
        }
        let (end_pat, other) = if rest.starts_with("<!--") {
            ("-->", true)
        } else if rest.starts_with("<![CDATA[") {
            ("]]>", true)
        } else if rest.starts_with("<?") {
            ("?>", true)
        } else if rest.starts_with("<!") {
            (">", true)
        } else {
            ("", false)
        };
        if other {
            let end = rest.find(end_pat).map(|e| e + end_pat.len()).unwrap_or(rest.len());
            toks.push(Tok::Other(rest[..end].to_string()));
            rest = &rest[end..];
            continue;
        }
        // etiqueta: buscar el '>' que no esté entre comillas
        let mut quote: Option<char> = None;
        let mut end = None;
        for (ix, c) in rest.char_indices().skip(1) {
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if c == '"' || c == '\'' => quote = Some(c),
                None if c == '>' => {
                    end = Some(ix + 1);
                    break;
                }
                None if c == '<' => break,
                None => {}
            }
        }
        let Some(end) = end else {
            // un '<' suelto: se trata como texto
            toks.push(Tok::Text(rest[..1].to_string()));
            rest = &rest[1..];
            continue;
        };
        let raw = rest[..end].to_string();
        rest = &rest[end..];
        let inner = raw[1..raw.len() - 1].trim();
        if let Some(name) = inner.strip_prefix('/') {
            toks.push(Tok::Close(name.trim().to_string(), raw));
        } else {
            let name: String = inner.chars().take_while(|c| !c.is_whitespace() && *c != '/').collect();
            if name.is_empty() {
                toks.push(Tok::Text(raw));
                continue;
            }
            let self_closing = inner.ends_with('/');
            toks.push(Tok::Open { name, raw, self_closing });
        }
    }
    Ok(toks)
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

    #[test]
    fn formats_xml_and_html() {
        let x = pretty_markup("<?xml version=\"1.0\"?><a x=\"1>2\"><b>hola</b><c/><d><e>1</e></d><!-- nota --></a>", true).unwrap();
        assert_eq!(
            x,
            "<?xml version=\"1.0\"?>\n<a x=\"1>2\">\n  <b>hola</b>\n  <c/>\n  <d>\n    <e>1</e>\n  </d>\n  <!-- nota -->\n</a>"
        );
        assert!(pretty_markup("<a><b></a>", true).is_err());
        assert!(pretty_markup("<a>", true).is_err());
        let h = pretty_markup("<html><head><meta charset=utf-8><script>if (a<b) {x()}</script></head><body><p>Hola<br>mundo</p></body></html>", false).unwrap();
        assert!(h.contains("  <head>\n    <meta charset=utf-8>\n    <script>if (a<b) {x()}</script>"), "{h}");
        assert!(h.contains("<br>"));
        assert_eq!(syntax_for("application/xml; charset=utf-8", ""), "html");
        assert_eq!(syntax_for("", "  {\"a\":1}"), "json");
        assert_eq!(syntax_for("text/plain", "hola"), "text");
    }
}
