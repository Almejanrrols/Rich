# Rich

`Rich` es una utilidad Win32 nativa y ultraligera que empaqueta varios PNG con
transparencia en un único `.ico` multi-resolución, incrustando los PNG tal cual
(sin recodificar ni reescalar). Sin dependencias externas: la API de Win32 se
declara directamente y el manifiesto y el icono de la aplicación los genera
`build.rs` como objeto COFF, sin `rc.exe` ni `windres`.

## Uso

1. Arrastra los PNG sobre la ventana (o haz clic en el panel para elegirlos) en
   la página inicial. Se admiten hasta 5 PNG cuadrados de hasta 256 px, sin
   repetir tamaño; las vistas previas se muestran a tamaño real.
2. Al cargarlos, Rich empaqueta el `.ico` en memoria y pasa automáticamente a
   **Previsualización**, donde puedes revisar los iconos y pulsar **Siguiente**.
3. En **Exportar** elige **Exportar** o **Copiar**; **Atrás** vuelve a la página
   anterior.

En `assets/icon/` se incluyen PNG de ejemplo (16, 32, 64, 128 y 256 px) que
también forman el icono de la aplicación. Rich arranca vacío y no modifica esos
archivos.

Al copiar, el icono queda en el portapapeles como `CF_DIB`, `CF_DIBV5`, `PNG`
(el PNG mayor) y `CF_HDROP` (archivo `%TEMP%\Rich\icon.ico`).

## Interfaz configurable: Ohya (`ui.ini`)

La interfaz se describe en `ui.ini` usando **Ohya**, el lenguaje declarativo de
Rich. Se incrusta en el ejecutable al compilar: edita `ui.ini` y vuelve a
ejecutar `build.ps1` para aplicar los cambios. Si el archivo tiene algún error,
Rich muestra un mensaje con el número de línea.

Ejemplo:

```ini
titlebar=Rich

[PAGE 1]
title="Arrastra aquí los archivos"
text="PNG cuadrados de hasta 256 px · máximo 5 archivos (16, 32, 64, 128 y 256 px)."
%PREVIEWZONE% %DROPANDSELECT%
drop-text="Suelta aquí tus PNG"
select-text="o haz clic para seleccionarlos"
when DAS-have-files = True: go to [PAGE 2]

[PAGE 2]
title="Previsualización"
text="Observa si los iconos se ven bien."
%PREVIEWZONE% from [PAGE 1]
%BUTTON% text="Atrás" align=left
when button-clicked = True: go to [PAGE 1]
%BUTTON% text="Siguiente"
when button-clicked = True: go to [PAGE 3]

[PAGE 3]
title="Exportar"
text="icon.ico · %COUNT% %imagen/imágenes% · %SIZE%. Elige dónde guardarlo o cópialo al portapapeles."
%PREVIEWZONE% from [PAGE 1]
%BUTTON% text="Atrás" align=left
when button-clicked = True: go to [PAGE 2]
%BUTTON% text="Exportar" align=right
when button-clicked = True: export
%BUTTON% text="Copiar" align=right
when button-clicked = True: copy
```

### Sintaxis de Ohya

- Líneas vacías y comentarios que empiezan por `;` o `#` se ignoran. Se admite
  BOM UTF-8 y finales de línea CRLF o LF.
- Antes de la primera página solo se admite `titlebar="..."` (título de la
  ventana).
- Cada página empieza por `[PAGE N]`. Propiedades disponibles:
  - `title="..."`: encabezado de la página.
  - `text="..."`: subtítulo; si no hay comillas de cierre se toma el resto de
    la línea. Admite los marcadores de abajo.
  - `text-with-files="..."`: subtítulo alternativo cuando ya hay archivos
    cargados.
  - `window-title="..."`: título de la ventana para esa página; si falta se usa
    `titlebar`.
  - `drop-text="..."` y `select-text="..."`: las dos líneas del panel vacío de
    la vista previa (`Suelta aquí tus PNG` y el texto para seleccionar).
- Widgets:
  - `%PREVIEWZONE%`: panel central. Vacío muestra un recuadro discontinuo con
    las pistas; con archivos pinta las vistas previas a tamaño real y sus
    etiquetas (`256 px`, `11,4 KB`).
  - `%PREVIEWZONE% from [PAGE N]`: reutiliza la vista previa de otra página, que
    debe tener `%PREVIEWZONE%`. Es la forma de mostrar en las páginas de
    previsualización y exportación la misma zona que la página inicial.
  - `%PREVIEWZONE% %DROPANDSELECT%`: en la misma línea, permite soltar archivos
    sobre el panel y hacer clic en él para abrir el diálogo de selección; al
    soltar archivos desde otra página también se procesan. `%DROPANDSELECT%` no
    puede ir en una línea aparte: debe acompañar a `%PREVIEWZONE%` en la misma
    línea.
  - `%BUTTON% text="Etiqueta" [align=left|right]`: botón en la barra inferior.
    Por defecto se alinea a la derecha; los botones `align=left` se colocan a
    la izquierda en el orden declarado. En el grupo de la derecha el primer
    botón declarado tiene preferencia y ocupa el extremo derecho, y los
    siguientes se colocan a su izquierda: si `Exportar` va antes que `Copiar`,
    `Exportar` queda a la derecha de `Copiar`. Se admiten
    `text="Etiqueta"` y `text "Etiqueta"`. La siguiente línea debe asignarle
    una acción: `when button-clicked = True: <acción>`.
- Reglas `when`:
  - `when button-clicked = True: <acción>`: asigna la acción al `%BUTTON%`
    anterior.
  - `when DAS-have-files = True: <acción>`: se ejecuta cuando se cargan archivos
    mediante un widget `%PREVIEWZONE% %DROPANDSELECT%` (por ejemplo,
    `go to [PAGE 2]` para saltar a la previsualización). Volver a la página con
    archivos ya cargados no dispara la regla; solo lo hace una carga nueva.
  - `True` y `False` no distinguen mayúsculas; una regla con `False` se ignora.
- Acciones:
  - `export`: abre el diálogo Guardar como y escribe el `.ico`.
  - `copy`: copia el icono al portapapeles.
  - `select`: abre el diálogo para elegir PNG.
  - `go to [PAGE N]`: navega a otra página.
  - `exit`: cierra Rich.
  - `convert`: empaqueta de nuevo el `.ico` y pasa a la página siguiente; el
    botón con esta acción solo se muestra cuando hay archivos cargados.
- Marcadores en `text` y `text-with-files`:
  - `%COUNT%`: número de archivos cargados.
  - `%SIZE%`: tamaño del `.ico` generado (p. ej. `28,7 KB`).
  - `%singular/plural%`: elige una forma según si hay un solo archivo
    (`%imagen/imágenes%` → `imagen` con 1, `imágenes` con 5;
    `%archivo/archivos%` → `archivo` con 1, `archivos` con varios).

El `.ico` se empaqueta automáticamente al cargar los archivos, de modo que
`%SIZE%`, `export` y `copy` están disponibles en las páginas siguientes sin
necesidad de una acción intermedia. Los mensajes de estado
(`archivo.ico exportado correctamente.`, `Icono copiado al portapapeles.` o el
error correspondiente) se dibujan encima de la barra de botones.

## Compilar

Requisitos: Rust estable con `cargo`. No hacen falta Visual Studio Build Tools
ni el Windows SDK: `build.ps1` usa la toolchain GNU de Rust
(`x86_64-pc-windows-gnu`) y el enlazador `rust-lld` que ya incluye Rust. Si
solo hubiera toolchain MSVC, el script compila con la toolchain activa.

Desde la raíz del repositorio:

```powershell
powershell -ExecutionPolicy Bypass -File .\build.ps1
```

El script ejecuta `cargo test --locked` y `cargo build --release --locked`, y
copia el ejecutable a `dist\Rich.exe`. Para omitir las pruebas:

```powershell
powershell -ExecutionPolicy Bypass -File .\build.ps1 -SkipTests
```

Compilación manual equivalente (toolchain GNU):

```powershell
$env:RUSTFLAGS = "-C linker=rust-lld"
cargo test --locked
cargo build --release --locked
```

El binario queda en `target\x86_64-pc-windows-gnu\release\rich.exe` cuando
`build.ps1` usa el target GNU desde una toolchain MSVC, o en
`target\release\rich.exe` si la toolchain activa ya es la usada. En ambos casos
el script lo copia a `dist\Rich.exe`.

En GitHub Actions, `.github/workflows/build.yml` ejecuta `build.ps1` en
`windows-latest` para cada push y pull request, y publica `dist\Rich.exe` como
artefacto de la ejecución.

## Estructura

```text
Rich/
├── .github/workflows/build.yml  # CI: pruebas, release y artefacto Rich.exe
├── .gitignore
├── Cargo.toml
├── Cargo.lock
├── build.rs          # icono y manifiesto PE (recursos COFF), sin rc.exe
├── build.ps1         # pruebas + build release + copia a dist\Rich.exe
├── ui.ini            # interfaz Ohya incrustada al compilar
├── assets/
│   └── icon/         # 16.png, 32.png, 64.png, 128.png y 256.png
└── src/
    ├── main.rs       # ventana Win32, controles, pintado y flujo de la app
    ├── config.rs     # parser de Ohya (ui.ini) y marcadores de texto
    ├── icon.rs       # validación de PNG y empaquetado .ico
    └── clipboard.rs  # GDI+ dinámico y copia al portapapeles
```

`target/` y `dist/` son salidas de compilación y están excluidas en
`.gitignore`. Los PNG de `assets/icon/` son a la vez el icono de la aplicación
y los datos de ejemplo de las pruebas.

## Pruebas

```powershell
powershell -ExecutionPolicy Bypass -File .\build.ps1
```

Las pruebas cubren el parser de `ui.ini` embebido y sus errores (widgets
combinados, fuentes de `%PREVIEWZONE% from [PAGE N]` y reglas
`DAS-have-files`), la expansión de marcadores y plurales `%singular/plural%`, el
empaquetado `.ico` con PNG crudos, la validación de archivos de Rich (orden,
límite de 5, PNG inválidos, no cuadrados, demasiado grandes y tamaños
duplicados) y la lectura de `HDROP`.
