# liquid-shell · estado y próximas tareas

## Hecho (v0.1.0, diciembre 2026)

**Base**
- Dock nativo en Rust (Win32 + Direct2D + `Windows.UI.Composition`), cristal Liquid Glass, magnificación, reordenar arrastrando, menú contextual, apps fijadas, apps de la Store con icono y nombre (AUMID desde el manifiesto).
- Oculta la barra de tareas de Windows y la devuelve al salir o si falla.
- Corre como administrador (tarea programada) para manejar ventanas elevadas; lanza apps sin elevar a través de Explorer.
- Consumo medido: ~57 MB privados, CPU ~0,1 % con animaciones.

**Dynamic Island** (`src/dock/island.rs`)
- Integrada en el borde superior (notch con "hombros"), compacta / expandida / avisos.
- Compacta: Claude trabajando (spinner + tiempo) y/o música (carátula + ecualizador), con transición animada entre estados.
- Expandida: música con progreso y controles, límites de Claude, actividad de sesiones de Claude Code, micrófono/cámara, portapapeles (solo en memoria), captura.
- Avisos: canción nueva, Claude terminado, Claude espera permiso, límite cerca, copiado, micrófono/cámara.

**Claude**
- `src/usage.rs`: uso y límites calculados dentro de liquid-shell (sin Python): WinHTTP, lectura incremental de `~/.claude/projects`, renovación del login, una consulta cada 5 min, últimos datos guardados.
- Hover con barras de color; panel de **Productividad** (sesiones que te esperan / trabajando, insignia); panel de **uso detallado** a dos columnas con la **semana del plan** (de reinicio a reinicio), detalle por día o semana entera, restablecimientos gratis (cuando Anthropic los devuelve).
- `src/activity.rs`: estados de las sesiones de Claude Code y micrófono/cámara en uso.

**Centro de control** (casilla de la bandeja)
- Wi-Fi/Bluetooth (o red y Configuración sin adaptador), lo que suena, modo oscuro, captura, notificaciones, brillo (DDC/CI), sonido con selector de salida, apps en segundo plano (bandeja propia `Shell_TrayWnd` que reenvía a explorer).

**Cursores estilo Mac**: dibujados por `tools/cursores.py`.

**Instalación**
- `instalador/`: `liquid-shell-setup.exe` gráfico con la marca JESUS LOPEZ DEV, ventana de cristal propia, miniatura del producto, interruptores animados, modo Actualizar (recuerda opciones, muestra versiones), avisos amables para problemas conocidos y "Avisar del fallo" con issue de GitHub rellena. Registra en Aplicaciones instaladas y desinstala con `--desinstalar`.
- `tools/empaquetar.ps1` → `dist\liquid-shell-setup.exe`. `instalar.ps1` compila desde el código y abre el instalador.
- Icono propio (`tools/icono.py` → `assets/icono.ico`) en ambos ejecutables.

## Hecho (v0.2.0 – v0.2.8, 14-15 diciembre 2026)

- **Varias pantallas**: dock e isla por pantalla (`Pantalla` en `src/dock.rs`, se intercambia con `usar`); el dock se esconde en todas a la vez; Configuración › Pantallas (Todas / Principal / Pantalla N). Avisos solo en la isla principal.
- **Pantalla completa**: juegos en exclusiva y en ventana sin bordes; con un juego abierto (aunque esté detrás) liquid-shell oculta todas sus ventanas (`modo_juego`), porque el cristal hacía ir el ratón a tirones.
- **Animaciones de Mac** en el dock (rebote al abrir, iconos que crecen y se deslizan) y al cerrar apps de la bandeja (se encogen y se desvanecen).
- **Actualizaciones automáticas** (`src/actualizar.rs`): GitHub Releases al minuto de arrancar y cada 6 h, aviso con botón en la isla, tarjeta en Configuración y botón de cristal en el dock; el instalador acepta `--actualizar`, se lanza fuera de la tarea programada y un `cmd` vigila para volver a arrancar liquid-shell. Diario en `%TEMP%\liquid-shell-instalacion.log`. Diagnóstico: `liquid-shell --version-json archivo`.
- Arreglos: Discord (apps de Squirrel) ya no sale dos veces; el menú Inicio no añade iconos; el panel de la bandeja no se cierra bajo el menú de clic derecho; "Toda la semana" vuelve al día actual; el reloj abre y cierra el calendario (Win+N); cursor de texto visible en fondos oscuros; liquid-shell y el instalador ya no fallan al cerrarse (salen con `TerminateProcess`); traer ventanas sin `AttachThreadInput`, sin teclas simuladas y sin el modo Alt+Tab (dejaban el cursor invisible); isla con "+N" si trabajan varias sesiones de Claude.

## Pendiente (para la próxima sesión, en orden)

1. **Cursor invisible en la segunda pantalla** (sigue en la 0.2.8): al traer desde el dock una ventana minimizada que está en la otra pantalla, el cursor no se ve hasta hacer clic. Con liquid-shell cerrado y Alt+Tab va bien. Ya descartado: nuestros cursores, AttachThreadInput, teclas simuladas, SwitchToThisWindow(true). Siguiente prueba: con liquid-shell abierto traerla con Alt+Tab (si falla, es la barra escondida o nuestras ventanas; si no, el clic del dock). Ideas: barra de tareas oculta (Shell_SecondaryTrayWnd), animación de minimizar hacia una barra oculta, foco en una ventana WS_EX_NOACTIVATE. La actualización con el botón ya funciona de principio a fin (0.2.7 y 0.2.8).
2. **Menú de clic derecho de las apps** del dock más parecido al de Windows (le gusta más el de Windows).
3. **Botón de Windows personalizado**: icono propio en el dock y, al pulsarlo, un panel nuestro con el widget que elija (falta que diga qué quiere dentro).
4. **Codex en la isla** junto a Claude (sus sesiones están en `~/.codex/sessions`), con aviso de "ha terminado".
5. **Menú de carpetas en cascada** al arrastrar un archivo sobre una carpeta (idea de su captura; sin valorar aún).
6. Medir el consumo con calma tras todo lo nuevo (esta noche: ~64-67 MB y 0,2-0,5 % de CPU).
## Próximas tareas

1. ~~Panel de Configuración~~ (hecho: `src/dock/ajustes.rs`; elementos, isla con ventanas maximizadas, cuenta de Claude, tema claro/oscuro/automático, consumo y medidor de memoria, CPU y GPU). Se abre con la rueda del centro de control, el menú de los widgets o `liquid-shell --ajustes`.
2. **Actualizaciones automáticas**: comprobar GitHub Releases una vez al día, aviso en la isla, notas del parche en Configuración y botón "Actualizar" que descarga y ejecuta el nuevo instalador.
3. ~~Publicar la primera release~~ (hecho: v0.1.0 publicada; las siguientes con GitHub CLI, ver CLAUDE.md).
4. Lo que tiene Seelen y aún no: varios monitores, escritorios virtuales, lanzador de apps (buscador), vista previa de ventanas al pasar el ratón, atajos de teclado, temas, idiomas.
5. Calendario y widgets de escritorio.
6. Animaciones de Mac en el dock (rebote al abrir apps).
7. Reducir el tamaño del instalador (icono de 256 px en PNG dentro del .ico).
8. Renombrar la carpeta local del proyecto de `vidrio` a `liquid-shell`.
9. Pendientes menores: crédito mensual de API (no disponible con el login de Claude Code); Vanguard y apps que no vuelven a registrar su icono de bandeja hasta reiniciarse.
