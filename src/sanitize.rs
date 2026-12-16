//! Política de imágenes del lector: solo se muestran imágenes cuya ruta es
//! RELATIVA al documento (p. ej. `./img/foto.png` o `img/foto.png`).
//!
//! Se bloquean (se reemplazan por un marcador de texto visible) las imágenes
//! cuya referencia es:
//!
//! - absoluta POSIX (`/etc/...`), UNC (`\\servidor\...`) o protocol-relative (`//host/...`);
//! - con letra de unidad Windows o cualquier esquema URI (`file:`, `http:`,
//!   `https:`, `data:`, `ftp:`, …);
//! - con componentes de traversal `..` (podrían salir del directorio del
//!   documento).
//!
//! Las definiciones de referencia (`[logo]: /abs`) con destino bloqueado se
//! reescriben a un destino inexistente (`imagen-bloqueada`), de modo que una
//! `![alt][logo]` no dispare ninguna lectura de disco.
//!
//! Limitación conocida (pragmática): el escaneo inline no interpreta todas
//! las sutilezas de escape de CommonMark (`\!\[…\]` se trata como imagen);
//! los bloques de código (vallas e indentado) nunca se modifican.

use crate::toc::CodeBlockTracker;

/// Reescribe el Markdown reemplazando toda imagen con destino no relativo
/// por un marcador de texto. Las líneas dentro de bloques de código (vallas
/// o indentadas) se copian intactas.
pub fn block_non_relative_images(markdown: &str) -> String {
    let mut tracker = CodeBlockTracker::new();
    let mut out: Vec<String> = Vec::new();
    for line in markdown.lines() {
        if tracker.is_code_line(line) {
            out.push(line.to_string());
            continue;
        }
        if let Some(rewritten) = sanitize_definition(line) {
            out.push(rewritten);
            continue;
        }
        out.push(sanitize_inline(line));
    }
    let mut result = out.join("\n");
    if markdown.ends_with('\n') {
        result.push('\n');
    }
    result
}

/// Decide si un destino de imagen está permitido (ruta relativa al
/// documento) o debe bloquearse.
fn is_allowed_image_dest(dest: &str) -> bool {
    if dest.is_empty() {
        return true;
    }
    // Esquema URI (file:, http:, https:, data:, ftp:, C:, …) => no relativa.
    if let Some(colon) = dest.find(':') {
        let scheme = &dest[..colon];
        let mut chars = scheme.chars();
        let first_alpha = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
        if first_alpha
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        {
            return false;
        }
    }
    // Absoluta POSIX, UNC (\\servidor\…) o protocol-relative (//host/…).
    if dest.starts_with('/') || dest.starts_with('\\') {
        return false;
    }
    // Traversal fuera del directorio del documento.
    if dest.split(['/', '\\']).any(|c| c == "..") {
        return false;
    }
    true
}

/// Reescritura de definiciones de referencia `[etiqueta]: destino` con
/// destino bloqueado: el destino pasa a `imagen-bloqueada` (ruta relativa
/// inexistente), de modo que una `![alt][etiqueta]` no dispare lecturas de
/// disco. Nota: si la misma etiqueta la usa un enlace, este quedará
/// apuntando a `imagen-bloqueada`; no hay lectura de disco en ese caso.
fn sanitize_definition(line: &str) -> Option<String> {
    let t = line.trim_start();
    if !t.starts_with('[') {
        return None;
    }
    let colon = t.find("]:")?;
    let label = &t[1..colon];
    if label.is_empty() || label.contains('[') {
        return None;
    }
    let dest_part = t[colon + 2..].trim();
    let dest = dest_part.split_whitespace().next().unwrap_or("");
    if is_allowed_image_dest(dest) {
        return None;
    }
    let prefix_len = line.len() - t.len();
    let prefix = &line[..prefix_len];
    Some(format!("{prefix}[{label}]: imagen-bloqueada"))
}

/// Escanea la línea en busca de imágenes inline `![alt](destino)` y
/// reemplaza por `[imagen bloqueada: alt]` las de destino no permitido.
fn sanitize_inline(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(pos) = rest.find("![") {
        // `![` escapado con barra invertida: texto literal.
        if pos > 0 && rest.as_bytes()[pos - 1] == b'\\' {
            out.push_str(&rest[..pos + 2]);
            rest = &rest[pos + 2..];
            continue;
        }
        out.push_str(&rest[..pos]);
        rest = &rest[pos..]; // ahora `rest` empieza en '!'

        // Alt: texto entre '!' + '[' y el siguiente ']' (sin anidar).
        let after_bang = &rest[1..]; // empieza en '['
        let alt_end = match after_bang.find(']') {
            None => {
                out.push_str(rest);
                break;
            }
            Some(q) => q,
        };
        let alt = &after_bang[1..alt_end];
        let after_alt = &after_bang[alt_end + 1..];

        // No es una imagen inline bien formada: copiar "![alt]" literal.
        if !after_alt.starts_with('(') {
            out.push_str(&rest[..alt_end + 2]);
            rest = after_alt;
            continue;
        }
        let close_paren = match after_alt.find(')') {
            None => {
                out.push_str(rest);
                break;
            }
            Some(r) => r,
        };
        let dest_part = &after_alt[1..close_paren];
        let dest = dest_part.split_whitespace().next().unwrap_or("");

        if is_allowed_image_dest(dest) {
            // Copiar "![alt](…… )" completo, incluyendo posible título.
            out.push_str(&rest[..alt_end + close_paren + 3]);
        } else {
            out.push_str(&format!("[imagen bloqueada: {alt}]"));
        }
        rest = &after_alt[close_paren + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relativa_se_preserva() {
        let md = "![logo](./img/logo.png)";
        assert_eq!(block_non_relative_images(md), md);
    }

    #[test]
    fn relativa_simple_se_preserva() {
        let md = "![logo](img/logo.png)";
        assert_eq!(block_non_relative_images(md), md);
    }

    #[test]
    fn absoluta_posix_se_bloquea() {
        let out = block_non_relative_images("![x](/etc/passwd)");
        assert!(out.contains("imagen bloqueada"), "{out}");
        assert!(!out.contains("/etc/passwd"));
    }

    #[test]
    fn unc_y_protocol_relative_se_bloquean() {
        assert!(block_non_relative_images("![x](\\\\srv\\share\\a.png)").contains("imagen bloqueada"));
        assert!(block_non_relative_images("![x](//host/a.png)").contains("imagen bloqueada"));
    }

    #[test]
    fn letra_de_unidad_se_bloquea() {
        assert!(block_non_relative_images("![x](C:/Users/Sergi/secreto.png)").contains("imagen bloqueada"));
        assert!(block_non_relative_images("![x](c:\\datos\\a.png)").contains("imagen bloqueada"));
    }

    #[test]
    fn esquema_uri_se_bloquea() {
        for dest in ["file:///etc/a.png", "https://example.com/a.png", "http://x/y.png", "data:image/png;base64,AAAA", "ftp://h/a.png"] {
            let out = block_non_relative_images(&format!("![x]({dest})"));
            assert!(out.contains("imagen bloqueada"), "{dest} → {out}");
        }
    }

    #[test]
    fn traversal_se_bloquea() {
        let out = block_non_relative_images("![x](../secrets/a.png)");
        assert!(out.contains("imagen bloqueada"), "{out}");
    }

    #[test]
    fn ruta_con_punto_punto_en_medio_se_bloquea() {
        let out = block_non_relative_images("![x](img/../../a.png)");
        assert!(out.contains("imagen bloqueada"), "{out}");
    }

    #[test]
    fn dentro_de_valla_intacta() {
        let md = "```bash\n![x](/etc/passwd)\n```\n";
        assert_eq!(block_non_relative_images(md), md);
    }

    #[test]
    fn dentro_de_codigo_indentado_intacta() {
        let md = "    ![x](/etc/passwd)\n";
        assert_eq!(block_non_relative_images(md), md);
    }

    #[test]
    fn definicion_absoluta_se_reescribe() {
        let md = "[logo]: /etc/passwd\n![v][logo]\n";
        let out = block_non_relative_images(md);
        assert!(out.contains("[logo]: imagen-bloqueada"), "{out}");
    }

    #[test]
    fn definicion_relativa_intacta() {
        let md = "[logo]: ./img/logo.png\n![v][logo]\n";
        assert_eq!(block_non_relative_images(md), md);
    }

    #[test]
    fn enlaces_no_se_tocan() {
        let md = "[link](/absoluta) y [otro](https://example.com)";
        assert_eq!(block_non_relative_images(md), md);
    }

    #[test]
    fn varios_en_una_linea() {
        let md = "![a](ok.png) texto ![b](/bad.png) fin ![c](./m.png)";
        let out = block_non_relative_images(md);
        assert!(out.contains("![a](ok.png)"));
        assert!(out.contains("imagen bloqueada: b"));
        assert!(out.contains("![c](./m.png)"));
    }

    #[test]
    fn imagen_con_titulo_se_bloquea_por_destino() {
        let out = block_non_relative_images("![x](/a.png \"titulo\")");
        assert!(out.contains("imagen bloqueada"), "{out}");
    }
}
