//! Parser de Ohya, el lenguaje declarativo en el que se describe la interfaz
//! de Rich (`ui.ini`).
//!
//! Usa ajustes globales, páginas `[PAGE N]` con `title`, `text` y botones
//! `%BUTTON%`, y reglas `when ... = True: <acción>`. Además de las acciones de navegación
//! (`go to [PAGE N]` y `exit`) Rich entiende las acciones propias `convert`,
//! `export`, `copy` y `select`, y los widgets `%PREVIEWZONE%` (panel de vistas
//! previas) y `%DROPANDSELECT%` (soltar archivos y hacer clic en el panel para
//! elegirlos). `%DROPANDSELECT%` va en la misma línea que `%PREVIEWZONE%`, y
//! `%PREVIEWZONE% from [PAGE N]` reutiliza la vista previa de otra página.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiConfig {
    pub titlebar: String,
    pub pages: Vec<Page>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub number: u32,
    pub title: Option<String>,
    /// Texto de la página cuando no hay archivos cargados (o siempre, si no
    /// existe `text-with-files`).
    pub text: Option<String>,
    /// Texto alternativo cuando ya hay archivos cargados.
    pub text_with_files: Option<String>,
    /// Título de la ventana para esta página. Si falta se usa `titlebar`.
    pub window_title: Option<String>,
    /// `%PREVIEWZONE%`: panel central con las vistas previas o la zona vacía.
    pub preview_zone: bool,
    /// `%PREVIEWZONE% from [PAGE N]`: página de la que toma la vista previa.
    pub preview_from: Option<u32>,
    /// `%PREVIEWZONE% %DROPANDSELECT%`: acepta archivos soltados y clic en el
    /// panel para abrir el diálogo de selección. También es la página a la que
    /// se vuelve tras soltar archivos desde otra página.
    pub drop_and_select: bool,
    /// Texto de la primera línea del panel vacío (`drop-text`).
    pub drop_text: Option<String>,
    /// Texto de la segunda línea del panel vacío (`select-text`).
    pub select_text: Option<String>,
    /// `when DAS-have-files = True: <acción>`: se ejecuta al cargar archivos
    /// mediante `%DROPANDSELECT%`.
    pub das_have_files: Option<ControlAction>,
    pub buttons: Vec<PageButton>,
}

impl Page {
    fn new(number: u32) -> Self {
        Self {
            number,
            title: None,
            text: None,
            text_with_files: None,
            window_title: None,
            preview_zone: false,
            preview_from: None,
            drop_and_select: false,
            drop_text: None,
            select_text: None,
            das_have_files: None,
            buttons: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonAlign {
    Left,
    #[default]
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageButton {
    pub label: String,
    pub align: ButtonAlign,
    pub action: Option<ControlAction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlAction {
    GoTo(u32),
    Exit,
    Convert,
    Export,
    Copy,
    Select,
}

impl UiConfig {
    /// Parsea el texto de `ui.ini`. Los errores incluyen la línea (1-based).
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut config = UiConfig {
            titlebar: String::new(),
            pages: Vec::new(),
        };
        let mut current: Option<Page> = None;
        let mut pending_click: Option<usize> = None;

        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }

            if line.starts_with('[') {
                if !line.ends_with(']') {
                    return Err(error(line_no, "cabecera de sección sin cerrar"));
                }
                let name = line[1..line.len() - 1].trim();
                let number = parse_page_number(name)
                    .ok_or_else(|| error(line_no, "solo se admite [PAGE N] como sección"))?;
                if let Some(mut page) = current.take() {
                    finish_page(&mut page, line_no)?;
                    config.pages.push(page);
                }
                pending_click = None;
                current = Some(Page::new(number));
                continue;
            }

            let Some(page) = current.as_mut() else {
                parse_global_line(&mut config, line, line_no)?;
                continue;
            };

            if let Some(rest) = strip_token(line, "%BUTTON%") {
                if let Some(previous) = pending_click.take() {
                    let label = page
                        .buttons
                        .get(previous)
                        .map(|button| button.label.clone())
                        .unwrap_or_default();
                    return Err(error(
                        line_no,
                        &format!("el botón '{label}' no tiene su línea de acción"),
                    ));
                }
                let (label, align) = parse_button(rest.trim())
                    .map_err(|message| error(line_no, &format!("botón: {message}")))?;
                page.buttons.push(PageButton {
                    label,
                    align,
                    action: None,
                });
                pending_click = Some(page.buttons.len() - 1);
                continue;
            }

            if starts_with_ignore_ascii_case(line, "%PREVIEWZONE%")
                || starts_with_ignore_ascii_case(line, "%DROPANDSELECT%")
            {
                parse_widget_line(page, line, line_no)?;
                continue;
            }

            if let Some(rest) = strip_token(line, "when ") {
                parse_when(page, rest, line_no, &mut pending_click)?;
                continue;
            }

            if let Some((key, value)) = line.split_once('=') {
                let value = value.trim();
                match key.trim().to_ascii_lowercase().as_str() {
                    "title" => {
                        page.title = Some(parse_quoted_string(value).map_err(|message| {
                            error(line_no, &format!("title: {message}"))
                        })?);
                    }
                    "text" => {
                        page.text = Some(parse_text_value(value).map_err(|message| {
                            error(line_no, &format!("text: {message}"))
                        })?);
                    }
                    "text-with-files" => {
                        page.text_with_files = Some(parse_text_value(value).map_err(
                            |message| error(line_no, &format!("text-with-files: {message}")),
                        )?);
                    }
                    "window-title" => {
                        page.window_title = Some(parse_text_value(value).map_err(|message| {
                            error(line_no, &format!("window-title: {message}"))
                        })?);
                    }
                    "drop-text" | "drop-hint" => {
                        page.drop_text = Some(parse_text_value(value).map_err(|message| {
                            error(line_no, &format!("drop-text: {message}"))
                        })?);
                    }
                    "select-text" | "select-hint" => {
                        page.select_text = Some(parse_text_value(value).map_err(|message| {
                            error(line_no, &format!("select-text: {message}"))
                        })?);
                    }
                    _ => return Err(error(line_no, "propiedad de página desconocida")),
                }
                continue;
            }

            return Err(error(line_no, "línea no reconocida en la página"));
        }

        if let Some(mut page) = current.take() {
            let line_no = text.lines().count().max(1);
            finish_page(&mut page, line_no)?;
            config.pages.push(page);
        }

        config.validate()?;
        Ok(config)
    }

    pub fn page_index(&self, number: u32) -> Option<usize> {
        self.pages.iter().position(|page| page.number == number)
    }

    /// Primera página con `%DROPANDSELECT%`, destino al soltar archivos.
    pub fn drop_page_index(&self) -> Option<usize> {
        self.pages.iter().position(|page| page.drop_and_select)
    }

    fn validate(&self) -> Result<(), String> {
        if self.titlebar.trim().is_empty() {
            return Err("falta titlebar en ui.ini".to_string());
        }
        if self.pages.is_empty() {
            return Err("ui.ini no contiene ninguna página".to_string());
        }
        for (index, page) in self.pages.iter().enumerate() {
            if self.pages[..index]
                .iter()
                .any(|other| other.number == page.number)
            {
                return Err(format!("[PAGE {}] está duplicada", page.number));
            }
            if page.drop_and_select && !page.preview_zone {
                return Err(format!(
                    "[PAGE {}]: %DROPANDSELECT% requiere %PREVIEWZONE% en la misma línea",
                    page.number
                ));
            }
            if let Some(source) = page.preview_from {
                if source == page.number {
                    return Err(format!(
                        "[PAGE {}]: %PREVIEWZONE% from no puede apuntar a la misma página",
                        page.number
                    ));
                }
                let Some(source_index) = self.page_index(source) else {
                    return Err(format!(
                        "[PAGE {}]: %PREVIEWZONE% from [PAGE {}] apunta a una página que no existe",
                        page.number, source
                    ));
                };
                if !self.pages[source_index].preview_zone {
                    return Err(format!(
                        "[PAGE {}]: %PREVIEWZONE% from [PAGE {}] debe apuntar a una página con %PREVIEWZONE%",
                        page.number, source
                    ));
                }
            }
            if let Some(action) = &page.das_have_files {
                if !page.drop_and_select {
                    return Err(format!(
                        "[PAGE {}]: when DAS-have-files requiere %PREVIEWZONE% %DROPANDSELECT% en la página",
                        page.number
                    ));
                }
                self.validate_action(page.number, index, "DAS-have-files", action)?;
            }
            for button in &page.buttons {
                let Some(action) = button.action.as_ref() else {
                    return Err(format!(
                        "[PAGE {}]: el botón '{}' no tiene acción",
                        page.number, button.label
                    ));
                };
                self.validate_action(
                    page.number,
                    index,
                    &format!("el botón '{}'", button.label),
                    action,
                )?;
            }
        }
        Ok(())
    }

    fn validate_action(
        &self,
        page_number: u32,
        page_index: usize,
        origin: &str,
        action: &ControlAction,
    ) -> Result<(), String> {
        match action {
            ControlAction::GoTo(target) => {
                if self.page_index(*target).is_none() {
                    return Err(format!(
                        "[PAGE {page_number}]: {origin} apunta a [PAGE {target}], que no existe"
                    ));
                }
            }
            ControlAction::Convert => {
                if page_index + 1 >= self.pages.len() {
                    return Err(format!(
                        "[PAGE {page_number}]: {origin}: 'convert' necesita una página siguiente"
                    ));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Sustituye en un texto los marcadores de Rich:
/// `%COUNT%` (número de archivos), `%SIZE%` (tamaño del `.ico`) y
/// `%singular/plural%` (según si hay un solo archivo). Los marcadores
/// desconocidos se dejan tal cual.
pub fn expand_text(template: &str, count: usize, size_text: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let token = &after[..end];
        let mut replaced = true;
        if token.eq_ignore_ascii_case("COUNT") {
            out.push_str(&count.to_string());
        } else if token.eq_ignore_ascii_case("SIZE") {
            out.push_str(size_text);
        } else if let Some((singular, plural)) = token.split_once('/') {
            out.push_str(if count == 1 { singular } else { plural });
        } else {
            replaced = false;
        }
        if !replaced {
            out.push('%');
            out.push_str(token);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn finish_page(page: &mut Page, line_no: usize) -> Result<(), String> {
    if let Some(button) = page.buttons.iter().find(|button| button.action.is_none()) {
        return Err(error(
            line_no,
            &format!("el botón '{}' no tiene su línea de acción", button.label),
        ));
    }
    Ok(())
}

fn parse_global_line(config: &mut UiConfig, line: &str, line_no: usize) -> Result<(), String> {
    let Some((key, value)) = line.split_once('=') else {
        return Err(error(line_no, "se esperaba clave=valor"));
    };
    match key.trim().to_ascii_lowercase().as_str() {
        "titlebar" => {
            config.titlebar = unquote(value.trim()).map_err(|message| error(line_no, &message))?;
        }
        _ => return Err(error(line_no, "propiedad global desconocida")),
    }
    Ok(())
}

fn parse_when(
    page: &mut Page,
    rest: &str,
    line_no: usize,
    pending_click: &mut Option<usize>,
) -> Result<(), String> {
    let Some((condition, consequence)) = rest.split_once(':') else {
        return Err(error(line_no, "falta ':' en la regla when"));
    };
    let Some((event, value)) = condition.split_once('=') else {
        return Err(error(line_no, "falta '=' en la regla when"));
    };
    let enabled = parse_bool(value.trim())
        .ok_or_else(|| error(line_no, "se esperaba True o False en la regla when"))?;
    let action = parse_control_action(consequence.trim())
        .map_err(|message| error(line_no, &format!("when: {message}")))?;
    if !enabled {
        return Ok(());
    }
    let event = event.trim();
    if event.eq_ignore_ascii_case("button-clicked") {
        let Some(index) = pending_click.take() else {
            return Err(error(
                line_no,
                "button-clicked sin %BUTTON% previo en la página",
            ));
        };
        let Some(button) = page.buttons.get_mut(index) else {
            return Err(error(line_no, "botón desconocido"));
        };
        if button.action.is_some() {
            return Err(error(line_no, "acción duplicada para el botón"));
        }
        button.action = Some(action);
        return Ok(());
    }
    if event.eq_ignore_ascii_case("DAS-have-files") {
        if let Some(index) = pending_click.take() {
            let label = page
                .buttons
                .get(index)
                .map(|button| button.label.clone())
                .unwrap_or_default();
            return Err(error(
                line_no,
                &format!("el botón '{label}' no tiene su línea de acción"),
            ));
        }
        if page.das_have_files.is_some() {
            return Err(error(line_no, "regla DAS-have-files duplicada en la página"));
        }
        page.das_have_files = Some(action);
        return Ok(());
    }
    Err(error(
        line_no,
        "evento when desconocido (se admite button-clicked o DAS-have-files)",
    ))
}

/// Parsea una línea de widget de vista previa:
/// `%PREVIEWZONE%`, `%PREVIEWZONE% from [PAGE N]` o
/// `%PREVIEWZONE% %DROPANDSELECT%` (los tokens pueden ir en cualquier orden).
fn parse_widget_line(page: &mut Page, line: &str, line_no: usize) -> Result<(), String> {
    let mut rest = line.trim();
    let mut preview = false;
    let mut drop_and_select = false;
    let mut from: Option<u32> = None;

    while !rest.is_empty() {
        if let Some(after) = strip_word(rest, "%PREVIEWZONE%") {
            if preview {
                return Err(error(line_no, "%PREVIEWZONE% está duplicado en la línea"));
            }
            preview = true;
            rest = after.trim_start();
            continue;
        }
        if let Some(after) = strip_word(rest, "%DROPANDSELECT%") {
            if drop_and_select {
                return Err(error(line_no, "%DROPANDSELECT% está duplicado en la línea"));
            }
            drop_and_select = true;
            rest = after.trim_start();
            continue;
        }
        if let Some(after) = strip_word(rest, "from") {
            if from.is_some() {
                return Err(error(line_no, "from duplicado en la línea de %PREVIEWZONE%"));
            }
            let after = after.trim_start();
            let Some(inside) = after.strip_prefix('[') else {
                return Err(error(line_no, "se esperaba 'from [PAGE N]'"));
            };
            let Some(close) = inside.find(']') else {
                return Err(error(line_no, "falta ']' en from [PAGE N]"));
            };
            let number = parse_page_number(inside[..close].trim())
                .ok_or_else(|| error(line_no, "página no válida en from [PAGE N]"))?;
            from = Some(number);
            rest = inside[close + 1..].trim_start();
            continue;
        }
        return Err(error(line_no, "línea de widget no reconocida"));
    }

    if !preview {
        return Err(error(
            line_no,
            "%DROPANDSELECT% debe ir en la misma línea que %PREVIEWZONE%",
        ));
    }
    if page.preview_zone {
        return Err(error(line_no, "%PREVIEWZONE% duplicado en la página"));
    }
    page.preview_zone = true;
    page.preview_from = from;
    page.drop_and_select = drop_and_select;
    Ok(())
}

fn parse_control_action(text: &str) -> Result<ControlAction, String> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("exit") {
        return Ok(ControlAction::Exit);
    }
    if text.eq_ignore_ascii_case("convert") {
        return Ok(ControlAction::Convert);
    }
    if text.eq_ignore_ascii_case("export") {
        return Ok(ControlAction::Export);
    }
    if text.eq_ignore_ascii_case("copy") {
        return Ok(ControlAction::Copy);
    }
    if text.eq_ignore_ascii_case("select") {
        return Ok(ControlAction::Select);
    }
    if text
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("go to"))
    {
        let target = text[5..].trim();
        let Some(inner) = target
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
        else {
            return Err("se esperaba 'go to [PAGE N]'".to_string());
        };
        let number = parse_page_number(inner.trim())
            .ok_or_else(|| "destino de página no válido".to_string())?;
        return Ok(ControlAction::GoTo(number));
    }
    Err("acción no soportada (go to [PAGE N], convert, export, copy, select o exit)".to_string())
}

/// Devuelve el texto después de `token` cuando `line` empieza por él sin
/// distinguir mayúsculas.
fn strip_token<'a>(line: &'a str, token: &str) -> Option<&'a str> {
    let prefix = line.get(..token.len())?;
    if prefix.eq_ignore_ascii_case(token) {
        Some(&line[token.len()..])
    } else {
        None
    }
}

fn starts_with_ignore_ascii_case(line: &str, token: &str) -> bool {
    strip_token(line, token).is_some()
}

/// Como `strip_token`, pero exige que el token termine en un espacio o al
/// final de la línea (así `from` no confunde `fromage`).
fn strip_word<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let rest = strip_token(line, word)?;
    if rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace) {
        Some(rest)
    } else {
        None
    }
}

/// Parsea `%BUTTON%`: `text="Etiqueta"` (o `text "Etiqueta"`, o sólo
/// `"Etiqueta"`) seguido de opciones opcionales como `align=left` o
/// `align=right`.
fn parse_button(input: &str) -> Result<(String, ButtonAlign), String> {
    let mut rest = input.trim();
    let label;
    if rest
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("text"))
    {
        let after = rest[4..].trim_start();
        let value = if let Some(value) = after.strip_prefix('=') {
            value.trim_start()
        } else if after.starts_with('"') {
            after
        } else {
            return Err("se esperaba text=\"Etiqueta\"".to_string());
        };
        let (parsed, remaining) = parse_quoted_prefix(value)?;
        label = parsed;
        rest = remaining.trim();
    } else if rest.starts_with('"') {
        let (parsed, remaining) = parse_quoted_prefix(rest)?;
        label = parsed;
        rest = remaining.trim();
    } else {
        return Err("se esperaba text=\"Etiqueta\"".to_string());
    }
    if label.is_empty() {
        return Err("la etiqueta del botón está vacía".to_string());
    }

    let mut align = ButtonAlign::Right;
    while !rest.is_empty() {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let token = &rest[..end];
        rest = rest[end..].trim();
        let Some((key, value)) = token.split_once('=') else {
            return Err(format!("opción de botón no reconocida: '{token}'"));
        };
        if key.eq_ignore_ascii_case("align") {
            if value.eq_ignore_ascii_case("left") {
                align = ButtonAlign::Left;
            } else if value.eq_ignore_ascii_case("right") {
                align = ButtonAlign::Right;
            } else {
                return Err(format!(
                    "alineación no válida: '{value}' (usa left o right)"
                ));
            }
        } else {
            return Err(format!("opción de botón desconocida: '{key}'"));
        }
    }
    Ok((label, align))
}

fn parse_page_number(name: &str) -> Option<u32> {
    let prefix = name.get(..4)?;
    if !prefix.eq_ignore_ascii_case("PAGE") {
        return None;
    }
    let rest = name.get(4..)?.trim();
    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

fn parse_bool(value: &str) -> Option<bool> {
    if value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// Parsea una cadena entre comillas que debe ocupar toda la entrada.
fn parse_quoted_string(input: &str) -> Result<String, String> {
    let (value, rest) = parse_quoted_prefix(input.trim())?;
    if !rest.trim().is_empty() {
        return Err("texto inesperado después de la comilla de cierre".to_string());
    }
    Ok(value)
}

/// Devuelve el valor sin comillas y el resto tras la comilla de cierre.
fn parse_quoted_prefix(input: &str) -> Result<(String, &str), String> {
    let mut chars = input.char_indices().peekable();
    match chars.next() {
        Some((_, '"')) => {}
        _ => return Err("se esperaba una cadena entre comillas".to_string()),
    }
    let mut out = String::new();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '"' => return Ok((out, &input[index + 1..])),
            '\\' => {
                if let Some(&(_, next)) = chars.peek() {
                    let escaped = match next {
                        '"' => Some('"'),
                        '\\' => Some('\\'),
                        'n' => Some('\n'),
                        'r' => Some('\r'),
                        't' => Some('\t'),
                        _ => None,
                    };
                    if let Some(escaped) = escaped {
                        out.push(escaped);
                        chars.next();
                        continue;
                    }
                }
                out.push('\\');
            }
            other => out.push(other),
        }
    }
    Err("falta la comilla de cierre".to_string())
}

/// Como en el instalador, una comilla de cierre ausente en `text=` se tolera
/// tomando el resto de la línea.
fn parse_text_value(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') {
        return match parse_quoted_prefix(trimmed) {
            Ok((value, rest)) => {
                if rest.trim().is_empty() {
                    Ok(value)
                } else {
                    Err("texto inesperado después de la comilla de cierre".to_string())
                }
            }
            Err(_) => Ok(trimmed[1..].to_string()),
        };
    }
    Ok(trimmed.to_string())
}

fn unquote(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.starts_with('"') {
        parse_quoted_string(trimmed)
    } else {
        Ok(trimmed.to_string())
    }
}

fn error(line_no: usize, message: &str) -> String {
    format!("Línea {line_no}: {message}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMBEDDED_UI: &str = include_str!("../ui.ini");

    #[test]
    fn parses_the_embedded_ui() {
        let config = UiConfig::parse(EMBEDDED_UI).unwrap();
        assert_eq!(config.titlebar, "Rich");
        assert_eq!(config.pages.len(), 3);
        assert_eq!(config.drop_page_index(), Some(0));

        let drop_page = &config.pages[0];
        assert_eq!(drop_page.number, 1);
        assert_eq!(drop_page.title.as_deref(), Some("Arrastra aquí los archivos"));
        assert!(drop_page.text.as_deref().unwrap().contains("PNG cuadrados"));
        assert!(drop_page.preview_zone);
        assert_eq!(drop_page.preview_from, None);
        assert!(drop_page.drop_and_select);
        assert_eq!(
            drop_page.drop_text.as_deref(),
            Some("Suelta aquí tus PNG")
        );
        assert_eq!(
            drop_page.select_text.as_deref(),
            Some("o haz click para seleccionarlos")
        );
        assert_eq!(drop_page.das_have_files, Some(ControlAction::GoTo(2)));
        assert!(drop_page.buttons.is_empty());

        let preview_page = &config.pages[1];
        assert_eq!(preview_page.number, 2);
        assert_eq!(preview_page.title.as_deref(), Some("Previsualización"));
        assert_eq!(
            preview_page.text.as_deref(),
            Some("Observa si los iconos se ven bien.")
        );
        assert!(preview_page.preview_zone);
        assert_eq!(preview_page.preview_from, Some(1));
        assert!(!preview_page.drop_and_select);
        assert_eq!(preview_page.das_have_files, None);
        let actions: Vec<(&str, ButtonAlign, Option<ControlAction>)> = preview_page
            .buttons
            .iter()
            .map(|button| (button.label.as_str(), button.align, button.action.clone()))
            .collect();
        assert_eq!(
            actions,
            vec![
                ("Atrás", ButtonAlign::Left, Some(ControlAction::GoTo(1))),
                ("Siguente", ButtonAlign::Right, Some(ControlAction::GoTo(3))),
            ]
        );

        let export_page = &config.pages[2];
        assert_eq!(export_page.number, 3);
        assert_eq!(export_page.title.as_deref(), Some("Exportar"));
        let export_text = export_page.text.as_deref().unwrap();
        assert!(export_text.contains("%COUNT%"));
        assert!(export_text.contains("%imagen/imágenes%"));
        assert!(export_text.contains("%SIZE%"));
        assert!(export_page.preview_zone);
        assert_eq!(export_page.preview_from, Some(1));
        assert!(!export_page.drop_and_select);
        let actions: Vec<(&str, ButtonAlign, Option<ControlAction>)> = export_page
            .buttons
            .iter()
            .map(|button| (button.label.as_str(), button.align, button.action.clone()))
            .collect();
        assert_eq!(
            actions,
            vec![
                ("Atrás", ButtonAlign::Left, Some(ControlAction::GoTo(2))),
                ("Exportar", ButtonAlign::Right, Some(ControlAction::Export)),
                ("Copiar", ButtonAlign::Right, Some(ControlAction::Copy)),
            ]
        );
    }

    #[test]
    fn parses_go_to_and_tolerates_comments_bom_and_plain_values() {
        let text = "\u{feff}; comentario\n# otro\ntitlebar = Rich\n\n[PAGE 3]\ntitle=\"Hola\"\ntext=Texto sin comillas\n%PREVIEWZONE% %DROPANDSELECT%\ndrop-hint=\"Suelta\"\nselect-hint=\"Elige\"\n%BUTTON% text \"Ir\"\nwhen button-clicked = True: go to [PAGE 7]\n\n[PAGE 7]\ntitle=\"Fin\"\n";
        let config = UiConfig::parse(text).unwrap();
        assert_eq!(config.titlebar, "Rich");
        assert_eq!(config.pages[0].text.as_deref(), Some("Texto sin comillas"));
        assert!(config.pages[0].preview_zone);
        assert!(config.pages[0].drop_and_select);
        assert_eq!(config.pages[0].drop_text.as_deref(), Some("Suelta"));
        assert_eq!(config.pages[0].select_text.as_deref(), Some("Elige"));
        assert_eq!(
            config.pages[0].buttons[0].action,
            Some(ControlAction::GoTo(7))
        );
    }

    #[test]
    fn rejects_invalid_button_and_widget_definitions() {
        let missing_action = "titlebar=Rich\n[PAGE 1]\n%BUTTON% text=\"Convertir\"\n%PREVIEWZONE%\n";
        let error = UiConfig::parse(missing_action).unwrap_err();
        assert!(error.contains("no tiene su línea de acción"), "{error}");

        let unknown_widget = "titlebar=Rich\n[PAGE 1]\n%PROGRESSBAR%\n";
        let error = UiConfig::parse(unknown_widget).unwrap_err();
        assert!(error.contains("Línea 3"), "{error}");

        let orphan_when = "titlebar=Rich\n[PAGE 1]\nwhen button-clicked = True: exit\n";
        let error = UiConfig::parse(orphan_when).unwrap_err();
        assert!(error.contains("sin %BUTTON% previo"), "{error}");

        let unknown_event = "titlebar=Rich\n[PAGE 1]\n%BUTTON% text=\"Salir\"\nwhen closebutton-clicked = True: exit\n";
        let error = UiConfig::parse(unknown_event).unwrap_err();
        assert!(error.contains("evento when desconocido"), "{error}");

        let bad_action =
            "titlebar=Rich\n[PAGE 1]\n%BUTTON% text=\"Salir\"\nwhen button-clicked = True: fly\n";
        let error = UiConfig::parse(bad_action).unwrap_err();
        assert!(error.contains("acción no soportada"), "{error}");

        let missing_button_action_duplicate = "titlebar=Rich\n[PAGE 1]\n%BUTTON% text=\"Uno\"\n%BUTTON% text=\"Dos\"\nwhen button-clicked = True: exit\n";
        let error = UiConfig::parse(missing_button_action_duplicate).unwrap_err();
        assert!(error.contains("el botón 'Uno' no tiene su línea de acción"), "{error}");

        let bad_align = "titlebar=Rich\n[PAGE 1]\n%BUTTON% text=\"Salir\" align=center\nwhen button-clicked = True: exit\n";
        let error = UiConfig::parse(bad_align).unwrap_err();
        assert!(error.contains("alineación no válida"), "{error}");

        let bad_option = "titlebar=Rich\n[PAGE 1]\n%BUTTON% text=\"Salir\" color=red\nwhen button-clicked = True: exit\n";
        let error = UiConfig::parse(bad_option).unwrap_err();
        assert!(error.contains("opción de botón desconocida"), "{error}");

        let empty_label = "titlebar=Rich\n[PAGE 1]\n%BUTTON% text=\"\"\nwhen button-clicked = True: exit\n";
        let error = UiConfig::parse(empty_label).unwrap_err();
        assert!(error.contains("etiqueta del botón está vacía"), "{error}");
    }

    #[test]
    fn rejects_invalid_page_references_and_widgets() {
        let missing_titlebar = "[PAGE 1]\ntitle=\"Hola\"\n";
        let error = UiConfig::parse(missing_titlebar).unwrap_err();
        assert!(error.contains("titlebar"), "{error}");

        let no_pages = "titlebar=Rich\n";
        let error = UiConfig::parse(no_pages).unwrap_err();
        assert!(error.contains("ninguna página"), "{error}");

        let drop_alone = "titlebar=Rich\n[PAGE 1]\n%DROPANDSELECT%\n";
        let error = UiConfig::parse(drop_alone).unwrap_err();
        assert!(
            error.contains("%DROPANDSELECT% debe ir en la misma línea que %PREVIEWZONE%"),
            "{error}"
        );

        let bad_target = "titlebar=Rich\n[PAGE 1]\n%BUTTON% text=\"Ir\"\nwhen button-clicked = True: go to [PAGE 9]\n";
        let error = UiConfig::parse(bad_target).unwrap_err();
        assert!(error.contains("apunta a [PAGE 9]"), "{error}");

        let duplicated = "titlebar=Rich\n[PAGE 1]\n[PAGE 1]\n";
        let error = UiConfig::parse(duplicated).unwrap_err();
        assert!(error.contains("duplicada"), "{error}");

        let convert_last = "titlebar=Rich\n[PAGE 1]\n%BUTTON% text=\"Convertir\"\nwhen button-clicked = True: convert\n";
        let error = UiConfig::parse(convert_last).unwrap_err();
        assert!(error.contains("necesita una página siguiente"), "{error}");
    }

    #[test]
    fn validates_preview_sources_and_das_rules() {
        let missing_source =
            "titlebar=Rich\n[PAGE 1]\n%PREVIEWZONE% from [PAGE 9]\n";
        let error = UiConfig::parse(missing_source).unwrap_err();
        assert!(error.contains("apunta a una página que no existe"), "{error}");

        let source_without_preview =
            "titlebar=Rich\n[PAGE 1]\ntitle=\"Hola\"\n[PAGE 2]\n%PREVIEWZONE% from [PAGE 1]\n";
        let error = UiConfig::parse(source_without_preview).unwrap_err();
        assert!(
            error.contains("debe apuntar a una página con %PREVIEWZONE%"),
            "{error}"
        );

        let self_reference =
            "titlebar=Rich\n[PAGE 1]\n%PREVIEWZONE% from [PAGE 1]\n";
        let error = UiConfig::parse(self_reference).unwrap_err();
        assert!(error.contains("misma página"), "{error}");

        let das_rule_without_das = "titlebar=Rich\n[PAGE 1]\n%PREVIEWZONE%\nwhen DAS-have-files = True: exit\n";
        let error = UiConfig::parse(das_rule_without_das).unwrap_err();
        assert!(
            error.contains("when DAS-have-files requiere %PREVIEWZONE% %DROPANDSELECT%"),
            "{error}"
        );

        let das_rule_bad_target = "titlebar=Rich\n[PAGE 1]\n%PREVIEWZONE% %DROPANDSELECT%\nwhen DAS-have-files = True: go to [PAGE 9]\n";
        let error = UiConfig::parse(das_rule_bad_target).unwrap_err();
        assert!(error.contains("apunta a [PAGE 9]"), "{error}");

        let das_rule_with_pending_button =
            "titlebar=Rich\n[PAGE 1]\n%PREVIEWZONE% %DROPANDSELECT%\n%BUTTON% text=\"Ir\"\nwhen DAS-have-files = True: exit\n";
        let error = UiConfig::parse(das_rule_with_pending_button).unwrap_err();
        assert!(
            error.contains("el botón 'Ir' no tiene su línea de acción"),
            "{error}"
        );

        let das_disabled = "titlebar=Rich\n[PAGE 1]\n%PREVIEWZONE% %DROPANDSELECT%\nwhen DAS-have-files = False: exit\n";
        let config = UiConfig::parse(das_disabled).unwrap();
        assert_eq!(config.pages[0].das_have_files, None);
    }

    #[test]
    fn expands_placeholders_and_plurals() {
        let template = "%COUNT% %archivo/archivos% %listo/listos% · suelta otros PNG para reemplazarlos";
        assert_eq!(
            expand_text(template, 1, "4,6 KB"),
            "1 archivo listo · suelta otros PNG para reemplazarlos"
        );
        assert_eq!(
            expand_text(template, 5, "28,7 KB"),
            "5 archivos listos · suelta otros PNG para reemplazarlos"
        );

        let result = "icon.ico · %COUNT% %imagen/imágenes% · %SIZE%. Elige dónde guardarlo o cópialo al portapapeles.";
        assert_eq!(
            expand_text(result, 5, "28,7 KB"),
            "icon.ico · 5 imágenes · 28,7 KB. Elige dónde guardarlo o cópialo al portapapeles."
        );
        assert_eq!(
            expand_text(result, 1, "4,6 KB"),
            "icon.ico · 1 imagen · 4,6 KB. Elige dónde guardarlo o cópialo al portapapeles."
        );

        assert_eq!(expand_text("100% %DESCONOCIDO%", 2, "x"), "100% %DESCONOCIDO%");
        assert_eq!(
            expand_text("%{archivo|archivos}%", 1, "x"),
            "%{archivo|archivos}%"
        );
    }
}
