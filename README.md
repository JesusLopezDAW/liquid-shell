# liquid-shell

**by JESUS LOPEZ DEV**

Shell nativo y ligero para Windows 11 con estilo *Liquid Glass*: un dock flotante de cristal, una Dynamic Island y un centro de control que sustituyen a la barra de tareas, con todas sus funciones pero más cómodas y productivas, y pensado para trabajar con Claude.

Escrito en Rust sobre Win32, Direct2D/DirectWrite y `Windows.UI.Composition` (desenfoque real con `HostBackdropBrush`). Sin Electron ni WebView: unos 65 MB de RAM y sin temporizadores rápidos cuando no hay animaciones.

## Instalación

Necesitas Windows 11. En el otro PC:

1. Descarga el proyecto: botón **Code → Download ZIP** en GitHub (o `git clone https://github.com/JesusLopezDAW/liquid-shell.git`) y descomprímelo.
2. Clic derecho en **`instalar.ps1` → Ejecutar con PowerShell** (o en una terminal: `powershell -ExecutionPolicy Bypass -File instalar.ps1`).
3. Acepta el aviso de administrador y sigue la guía. El instalador:
   - instala lo que falte con `winget` (te pregunta antes): Rust y las herramientas de compilación para compilar liquid-shell, Python para el servicio de uso de Claude y, si hace falta, Node.js y Claude Code;
   - te abre Claude Code para que inicies sesión (`/login`) una sola vez: así salen los límites de tu plan;
   - copia todo a `%LOCALAPPDATA%\Programs\liquid-shell`;
   - deja liquid-shell y el servicio de uso arrancando al iniciar sesión (liquid-shell como administrador, sin avisos);
   - desactiva Seelen UI si lo tenías (te pregunta) y, si quieres, pone los cursores estilo Mac.

Se puede volver a ejecutar para actualizar. Para quitarlo: `desinstalar.ps1` (devuelve la barra de tareas y los cursores originales; tu configuración de `%APPDATA%\liquid-shell` se conserva salvo con `-BorrarConfiguracion`).

Si liquid-shell se cierra o falla, la barra de tareas de Windows vuelve a aparecer sola.

## Funciones

**Dock**
- Apps fijadas y ventanas abiertas agrupadas por app (también las de la Microsoft Store, con su icono y nombre), con indicador de la activa.
- Magnificación al pasar el ratón, como en macOS; se esconde cuando una ventana lo tapa.
- Reordenar arrastrando; menú del clic derecho para abrir, fijar, cambiar de ventana o cerrar.

**Elementos del dock**
- **Claude**: porcentaje de sesión (5 h) y semana; el ratón encima muestra barras de color (verde, ámbar, rojo). Un clic abre **Productividad**: sesiones de Claude Code que te esperan (permiso o tu respuesta) o que están trabajando, con insignia en el dock.
- **Uso detallado de Claude**: límites con estimación de cuándo llegas al 100 %, reparto semanal por producto, restablecimientos gratis disponibles, y la **semana de tu plan** (de reinicio a reinicio) con detalle por día o de la semana entera: tokens, respuestas, proyectos y modelos (de Claude Code en este PC).
- **CPU y RAM** en anillos.
- **Centro de control**: Wi-Fi y Bluetooth (o red y Configuración si no hay adaptador), lo que suena, modo oscuro, captura, notificaciones, brillo del monitor (DDC/CI), sonido con selector de salida y las apps en segundo plano (iconos de la bandeja, con su clic y su menú).
- **Reloj** y fecha.

**Dynamic Island** (arriba, integrada en el borde de la pantalla)
- Cerrada: Claude trabajando con el tiempo que lleva, lo que suena (carátula y ecualizador), o tu uso de Claude; con transición animada entre estados.
- Abierta (ratón encima): música con progreso y controles, límites de Claude, actividad de tus sesiones de Claude Code, micrófono/cámara en uso, historial del portapapeles (solo en memoria; respeta lo que los gestores de contraseñas marcan como privado) y captura.
- Avisos: canción nueva, «Claude ha terminado», «Claude espera tu permiso», límite cerca, texto copiado, micrófono o cámara en uso.

**Cursores estilo Mac** (opcionales): flecha, mano, texto y rueda de espera animada, dibujados por `tools/cursores.py`.

## Datos de Claude

`servicio-claude/usage_server.py` es un pequeño servicio local (solo `127.0.0.1:47815`):
- lee las transcripciones de Claude Code (`~/.claude/projects`) para el detalle por día, proyecto y modelo;
- consulta los límites del plan a Anthropic con el inicio de sesión de Claude Code (`~/.claude/.credentials.json`) y lo renueva cuando caduca; como mucho una consulta cada 5 minutos (Anthropic admite unas 30 por hora);
- guarda los últimos límites buenos para mostrarlos al arrancar o si no hay conexión.

liquid-shell no lee ni guarda credenciales: solo pide los datos a ese servicio.

## Desarrollo

```powershell
cargo build --release
.\target\release\liquid-shell.exe                 # arranca (oculta la barra de tareas)
.\target\release\liquid-shell.exe --quit          # cierra la instancia abierta y devuelve la barra
.\target\release\liquid-shell.exe --keep-taskbar  # sin ocultar la barra nativa
```

liquid-shell corre como administrador para poder manejar también ventanas elevadas (Administrador de tareas). Para probar con clics simulados hay que lanzarlo sin elevar: Windows bloquea la entrada simulada hacia procesos elevados.

Estructura:
- `src/dock.rs` dock y paneles; `src/dock/island.rs` Dynamic Island.
- `src/tray.rs` bandeja del sistema (ventana `Shell_TrayWnd` propia que reenvía todo a la de explorer).
- `src/media.rs` música (controles multimedia del sistema), `src/audio.rs` volumen y salidas, `src/control.rs` centro de control.
- `src/activity.rs` sesiones de Claude Code y micrófono/cámara; `src/claude.rs` datos del servicio de uso.
- `src/glasswin.rs`, `src/gfx.rs` cristal y dibujo.

Configuración en `%APPDATA%\liquid-shell\`: `fijadas.txt` (apps fijadas; la primera vez se copian de la barra de Windows) y `orden.txt` (orden de los iconos).

## Contribuir

¿Te gusta? Dale una ⭐ al repositorio: ayuda a que más gente lo encuentre.

- **Ideas o fallos**: abre un [issue](https://github.com/JesusLopezDAW/liquid-shell/issues) contando qué esperabas y qué pasó (con captura si es visual).
- **Mejoras**: haz un fork, crea una rama y abre una pull request. Las reviso todas antes de aceptarlas.
- Más detalles en [CONTRIBUTING.md](CONTRIBUTING.md).

## Autor y licencia

Creado por **JESUS LOPEZ DEV** ([JesusLopezDAW](https://github.com/JesusLopezDAW)). Licencia MIT.
