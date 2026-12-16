//! Tabla de contenidos (TOC): extracción de encabezados del Markdown,
//! generación de anclas (slugs) y preparación del texto para que el
//! renderizador pueda hacer scroll a cada encabezado.
//!
//! egui_commonmark solo hace scroll a encabezados que tengan un id EXPLÍCITO
//! con la sintaxis `# Título {#id}`. Como los README normales no incluyen esa
//! sintaxis, inyectamos nosotros un `{#slug}` al final de cada línea de
//! encabezado. Así la navegación funciona con cualquier documento.

/// Un encabezado del documento para mostrar en la tabla de contenidos.
#[derive(Clone, Debug)]
pub struct Heading {
    /// Nivel del encabezado (1 = `#`, 2 = `##`, …, 6 = `######`).
    pub level: usize,
    /// Texto visible del encabezado (sin las almohadillas ni el `{#id}`).
    pub text: String,
    /// Ancla única usada para el scroll (coincide con el id inyectado).
    pub slug: String,
}

/// Resultado de procesar el Markdown: el texto listo para renderizar (con los
/// `{#slug}` inyectados) y la lista de encabezados extraídos.
pub struct TocResult {
    pub rendered_markdown: String,
    pub headings: Vec<Heading>,
}

/// Procesa el contenido Markdown: extrae los encabezados e inyecta un id
/// (`{#slug}`) en cada línea de encabezado que no lo tenga ya.
///
/// Respeta los bloques de código para no confundir líneas que empiezan por
/// `#` dentro del código con encabezados, siguiendo CommonMark:
///
/// - Vallas (``` o ~~~): el cierre exige la MISMA cantidad de caracteres de
///   valla que la apertura (o más) y no admite info string; solo espacios o
///   tabs finales.
/// - Código indentado (≥ 4 espacios o tab): termina en la primera línea
///   no vacía con menos de 4 espacios de indentación.
/// - Las líneas de apertura/cierre de valla con indentación ≥ 4 son código
///   indentado, no vallas.
///
/// Los ids existentes (`{#id}`) participan en la unicidad de anclas, y los
/// encabezados sin texto (`#` solo) no se incluyen en el TOC.
pub fn process(markdown: &str) -> TocResult {
    let mut headings: Vec<Heading> = Vec::new();
    let mut out_lines: Vec<String> = Vec::new();
    // Anclas finales ya asignadas (incluye ids existentes): garantiza que
    // ninguna se repita aunque un sufijo -1, -2… choque con otro slug literal.
    let mut taken_slugs: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Sufijos ya usados por slug base, para generar -1, -2… de forma estable.
    let mut base_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();

    // Estado compartido de bloques de código (vallas + indentado).
    let mut code = CodeBlockTracker::new();

    for line in markdown.lines() {
        // Dentro de un bloque de código (valla activa o código indentado):
        // se copia intacto, sin extraer ni inyectar ids.
        if code.is_code_line(line) {
            out_lines.push(line.to_string());
            continue;
        }

        let indent = indent_width(line);
        let trimmed = &line[indent..];

        // ¿Es una línea de encabezado ATX (`#`..`######` seguido de espacio)?
        if let Some((level, rest)) = parse_atx_heading(trimmed) {
            // Texto del encabezado, quitando un posible `{#id}` ya existente.
            let (visible, existing_id) = split_existing_id(rest);
            let text = visible.trim().to_string();

            // Encabezado sin texto (`#` solo): no aporta nada al TOC.
            if text.is_empty() {
                out_lines.push(line.to_string());
                continue;
            }

            let slug = if let Some(id) = existing_id {
                // Un id existente reserva su ancla: los slugs que generemos
                // después no pueden chocar con él.
                taken_slugs.insert(id.clone());
                id
            } else {
                let base = slugify(&text);
                let unique = unique_slug(&base, &mut base_counts, &mut taken_slugs);
                // Inyectamos el id al final de la línea de encabezado original,
                // preservando la indentación de la línea.
                let indent_str = &line[..indent];
                out_lines.push(format!(
                    "{indent_str}{} {} {{#{unique}}}",
                    "#".repeat(level),
                    text
                ));
                headings.push(Heading { level, text, slug: unique.clone() });
                continue;
            };

            headings.push(Heading { level, text, slug });
            out_lines.push(line.to_string());
            continue;
        }

        out_lines.push(line.to_string());
    }

    TocResult {
        rendered_markdown: out_lines.join("\n"),
        headings,
    }
}

/// Rastreador de contexto de bloque de código, compartido por `toc` y
/// `sanitize`: vallas (`` ` `` / `~`) con su longitud de apertura y código
/// indentado (≥ 4 espacios). Cada línea se evalúa y actualiza el estado.
pub(crate) struct CodeBlockTracker {
    fence: Option<(char, usize)>,
    in_indent_code: bool,
}

impl CodeBlockTracker {
    pub(crate) fn new() -> Self {
        Self { fence: None, in_indent_code: false }
    }

    /// Devuelve `true` si la línea pertenece a un bloque de código y avanza
    /// el estado con ella. Las líneas en blanco no alteran el estado. Una
    /// línea de APERTURA de valla es Markdown (devuelve `false`) y activa
    /// la valla; una de CIERRE es contenido de código (devuelve `true`) y
    /// desactiva la valla.
    pub(crate) fn is_code_line(&mut self, line: &str) -> bool {
        let indent = indent_width(line);
        let trimmed = &line[indent..];

        // Dentro de una valla: solo cierra una línea de cierre válida.
        if let Some((f, n)) = self.fence {
            if is_closing_fence(trimmed, f, n) {
                self.fence = None;
            }
            return true;
        }

        // Las líneas en blanco no alteran el estado de los bloques.
        if trimmed.trim().is_empty() {
            return false;
        }

        // Dentro de código indentado: sigue hasta una línea con < 4 espacios.
        if self.in_indent_code {
            if indent >= 4 {
                return true;
            }
            self.in_indent_code = false;
        }

        // Indentación ≥ 4 inicia código indentado.
        if indent >= 4 {
            self.in_indent_code = true;
            return true;
        }

        // Apertura de valla (CommonMark admite 0-3 espacios, ya descartados).
        if let Some((f, n)) = fence_opener(trimmed) {
            self.fence = Some((f, n));
            return false;
        }

        false
    }
}

/// Ancho de indentación en columnas (tab salta al próximo múltiplo de 4),
/// devuelto como índice de byte donde termina la indentación. Se corta en 4
/// porque esa es la frontera de código indentado de CommonMark.
fn indent_width(line: &str) -> usize {
    let mut cols = 0;
    let mut bytes = 0;
    for ch in line.chars() {
        match ch {
            ' ' => {
                cols += 1;
                bytes += 1;
            }
            '\t' => {
                cols = (cols / 4 + 1) * 4;
                bytes += 1;
            }
            _ => break,
        }
        if cols >= 4 {
            break;
        }
    }
    bytes
}

/// Detecta una apertura de valla: 3 o más veces el mismo carácter (`` ` ``
/// o `~`) al inicio de la línea (con 0-3 espacios ya descartados por el
/// chequeo de indentación).
fn fence_opener(trimmed: &str) -> Option<(char, usize)> {
    for f in ['`', '~'] {
        let count = trimmed.chars().take_while(|&c| c == f).count();
        if count >= 3 {
            return Some((f, count));
        }
    }
    None
}

/// Detecta una línea de cierre de valla válida según CommonMark: la misma
/// cantidad de caracteres de la apertura (o más), sin info string; solo
/// espacios o tabs finales después de la valla.
fn is_closing_fence(trimmed: &str, f: char, n: usize) -> bool {
    let s = trimmed.trim_end_matches([' ', '\t']);
    let count = s.chars().take_while(|&c| c == f).count();
    count >= n && count == s.chars().count()
}

/// Reconoce un encabezado ATX y devuelve (nivel, texto tras las almohadillas).
fn parse_atx_heading(trimmed: &str) -> Option<(usize, &str)> {
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    // Debe haber al menos un espacio tras las almohadillas.
    if !rest.starts_with(' ') && !rest.is_empty() {
        return None;
    }
    Some((hashes, rest.trim_start()))
}

/// Separa un posible `{#id}` al final del texto del encabezado.
/// Devuelve (texto_visible, Some(id)) si existía, o (texto, None) si no.
fn split_existing_id(text: &str) -> (&str, Option<String>) {
    let t = text.trim_end();
    if t.ends_with('}') {
        if let Some(open) = t.rfind("{#") {
            let id = &t[open + 2..t.len() - 1];
            // El id debe ir precedido de espacio (o al inicio) para no
            // capturar falsos positivos como `${#var}`, y contener solo
            // caracteres de ancla válidos, sin estar vacío (descarta `{#}`).
            let before_ok = open == 0 || t[..open].ends_with(|c: char| c.is_whitespace());
            if before_ok
                && !id.is_empty()
                && id.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
            {
                return (t[..open].trim_end(), Some(id.to_string()));
            }
        }
    }
    (text, None)
}

/// Convierte un texto de encabezado en un slug apto para ancla:
/// minúsculas, espacios a guiones, y solo caracteres alfanuméricos y guiones.
fn slugify(text: &str) -> String {
    let mut slug = String::with_capacity(text.len());
    let mut prev_dash = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                slug.push(lc);
            }
            prev_dash = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_')
            && !prev_dash
            && !slug.is_empty()
        {
            slug.push('-');
            prev_dash = true;
        }
        // El resto de caracteres (puntuación, emojis, …) se descartan.
    }
    // Quita un guion final sobrante.
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug.push_str("seccion");
    }
    slug
}

/// Garantiza que el slug sea único añadiendo un sufijo -1, -2, … si se repite.
fn unique_slug(
    base: &str,
    counts: &mut std::collections::HashMap<String, usize>,
    taken: &mut std::collections::HashSet<String>,
) -> String {
    if !taken.contains(base) {
        counts.insert(base.to_string(), 0);
        taken.insert(base.to_string());
        return base.to_string();
    }
    let mut n = counts.get(base).copied().unwrap_or(0);
    loop {
        n += 1;
        counts.insert(base.to_string(), n);
        let candidate = format!("{base}-{n}");
        if !taken.contains(&candidate) {
            taken.insert(candidate.clone());
            return candidate;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrae_encabezados_con_nivel_y_texto() {
        let md = "# Título\n\ntexto\n\n## Sub sección\n\n### Detalle";
        let r = process(md);
        assert_eq!(r.headings.len(), 3);
        assert_eq!(r.headings[0].level, 1);
        assert_eq!(r.headings[0].text, "Título");
        assert_eq!(r.headings[1].level, 2);
        assert_eq!(r.headings[1].text, "Sub sección");
        assert_eq!(r.headings[2].level, 3);
    }

    #[test]
    fn genera_slugs_correctos() {
        let md = "# Hola Mundo\n## Características (MVP)";
        let r = process(md);
        assert_eq!(r.headings[0].slug, "hola-mundo");
        assert_eq!(r.headings[1].slug, "características-mvp");
    }

    #[test]
    fn inyecta_id_en_la_linea_de_encabezado() {
        let md = "# Título";
        let r = process(md);
        assert!(r.rendered_markdown.contains("{#título}"));
    }

    #[test]
    fn respeta_id_existente() {
        let md = "# Título {#personalizado}";
        let r = process(md);
        assert_eq!(r.headings[0].slug, "personalizado");
        assert_eq!(r.headings[0].text, "Título");
    }

    #[test]
    fn ignora_almohadillas_en_bloques_de_codigo() {
        let md = "# Real\n\n```bash\n# esto es un comentario, no un encabezado\n```\n\n## Otra";
        let r = process(md);
        assert_eq!(r.headings.len(), 2);
        assert_eq!(r.headings[0].text, "Real");
        assert_eq!(r.headings[1].text, "Otra");
    }

    #[test]
    fn desambigua_slugs_duplicados() {
        let md = "# Uso\n## Uso\n### Uso";
        let r = process(md);
        assert_eq!(r.headings[0].slug, "uso");
        assert_eq!(r.headings[1].slug, "uso-1");
        assert_eq!(r.headings[2].slug, "uso-2");
    }

    // ---- Tests RED para la auditoría (A1, M1, B1, B2, B3) ----

    #[test]
    fn a1_no_toca_codigo_indentado() {
        let md = "# Real\n\n    # Nota en codigo\n";
        let r = process(md);
        assert_eq!(r.headings.len(), 1);
        assert!(!r.rendered_markdown.contains("Nota {#"), "inyecto en código: {}", r.rendered_markdown);
        assert!(r.rendered_markdown.contains("    # Nota en codigo"));
    }

    #[test]
    fn a1_codigo_indentado_termina_en_linea_normal() {
        let md = "    # Codigo\n\n# Fuera\n";
        let r = process(md);
        assert_eq!(r.headings.len(), 1);
        assert_eq!(r.headings[0].text, "Fuera");
    }

    #[test]
    fn m1_valla_cierre_requiere_misma_longitud() {
        // CommonMark: "```" (3) NO cierra una valla abierta con "````" (4).
        let md = "````\n# dentro\n```\n````\n\n# Fuera\n";
        let r = process(md);
        assert_eq!(r.headings.len(), 1);
        assert_eq!(r.headings[0].text, "Fuera");
    }

    #[test]
    fn m1_cierre_con_info_string_no_cierra() {
        // CommonMark: la valla de cierre no admite info string.
        let md = "```bash\n# dentro\n``` tail\n\n# Fuera\n";
        let r = process(md);
        assert_eq!(r.headings.len(), 0);
    }

    #[test]
    fn m1_cierre_con_espacios_finales_si_cierra() {
        let md = "```rust\n# dentro\n```   \n\n# Fuera\n";
        let r = process(md);
        assert_eq!(r.headings.len(), 1);
        assert_eq!(r.headings[0].text, "Fuera");
    }

    #[test]
    fn m1_valla_indentada_no_abre() {
        // "    ```" con indentación ≥ 4 es código, no valla.
        let md = "# Real\n\n    ```\n    # dentro\n\n# Fuera\n";
        let r = process(md);
        assert_eq!(r.headings.len(), 2);
        assert_eq!(r.headings[0].text, "Real");
        assert_eq!(r.headings[1].text, "Fuera");
    }

    #[test]
    fn m1_villa_ola_cierre_menor_no_confunde() {
        // La valla de cierre de ~ también exige longitud mínima.
        let md = "~~~~\n# dentro\n~~~\n~~~~\n\n# Fuera\n";
        let r = process(md);
        assert_eq!(r.headings.len(), 1);
        assert_eq!(r.headings[0].text, "Fuera");
    }

    #[test]
    fn b1_dolar_hash_no_es_id_existente() {
        // "${#var}" no es la sintaxis {#id}: el id debe ir precedido de
        // espacio y contener solo caracteres válidos.
        let md = "# Bash ${#var}\n";
        let r = process(md);
        assert_eq!(r.headings[0].text, "Bash ${#var}");
        assert_eq!(r.headings[0].slug, "bash-var");
    }

    #[test]
    fn b2_id_existente_participa_en_unicidad() {
        let md = "# Real {#todo}\n# TODO\n";
        let r = process(md);
        assert_eq!(r.headings[0].slug, "todo");
        assert_eq!(r.headings[1].slug, "todo-1");
    }

    #[test]
    fn b2_slugs_generados_no_colisionan_con_literales() {
        let md = "# A-1\n# A\n# A\n";
        let r = process(md);
        let mut slugs: Vec<&str> = r.headings.iter().map(|h| h.slug.as_str()).collect();
        slugs.sort();
        let n = slugs.len();
        slugs.dedup();
        assert_eq!(slugs.len(), n, "slugs duplicados: {:?}", r.headings);
    }

    #[test]
    fn b3_encabezado_vacio_no_aparece_en_toc() {
        let md = "#\n# Real\n";
        let r = process(md);
        assert_eq!(r.headings.len(), 1);
        assert_eq!(r.headings[0].text, "Real");
    }
}

