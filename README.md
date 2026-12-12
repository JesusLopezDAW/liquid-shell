# liquid-shell (Vidrio)

Shell nativo y ligero para Windows 11 con estilo *Liquid Glass*: un dock flotante de cristal y una Dynamic Island que sustituyen a la barra de tareas, manteniendo las funciones de Windows pero más cómodas y productivas.

Escrito en Rust sobre Win32, Direct2D/DirectWrite y `Windows.UI.Composition` (desenfoque real con `HostBackdropBrush`). Sin Electron ni WebView: unos 65 MB de RAM y sin temporizadores rápidos cuando no hay animaciones.

## Funciones

**Dock**
- Apps fijadas y ventanas abiertas agrupadas por app, con indicador de la activa.
- Magnificación al pasar el ratón, como en macOS.
- Reordenar arrastrando (el orden se guarda).
- Menú del clic derecho: nueva ventana, fijar/quitar, lista de ventanas, cerrar.
- Se esconde cuando una ventana lo tapa y vuelve al acercar el ratón al borde.

**Widgets del dock**
- Uso de Claude: límites de sesión (5 h) y semanal, con un panel detallado (estimación de cuándo se llega al 100 %, uso por modelo, últimos 7 días).
- CPU y RAM en anillos.
- Reloj y fecha.
- Bandeja del sistema: los iconos de notificación de las apps (clic y clic derecho funcionan como en Windows), volumen, salida de sonido, ajustes rápidos y notificaciones.

**Dynamic Island**
- Cerrada: cuelga del borde superior como un notch; muestra lo que suena, la cuenta atrás de enfoque o el uso de Claude. Con una ventana maximizada se reduce a una rayita.
- Abierta (ratón encima): música con carátula, progreso y controles; límites de Claude; temporizador de enfoque (25/50/5 min); historial del portapapeles (solo en memoria, respeta lo que los gestores de contraseñas marcan como privado); captura de pantalla.
- Avisos: canción nueva, enfoque terminado, Claude cerca del límite, texto copiado.

## Compilar

Requiere Rust (edición 2024) en Windows 11.

```powershell
cargo build --release
```

El ejecutable queda en `target\release\vidrio.exe`. Para instalarlo, cópialo a `dist\vidrio.exe` (la copia estable que usa el arranque automático, así se puede recompilar sin cerrarlo).

## Uso

```powershell
.\target\release\vidrio.exe            # arranca (oculta la barra de tareas de Windows)
.\target\release\vidrio.exe --quit     # cierra la instancia abierta y devuelve la barra
.\target\release\vidrio.exe --keep-taskbar   # no oculta la barra nativa
```

Para arrancarlo al iniciar sesión (como administrador, para poder manejar también ventanas elevadas como el Administrador de tareas):

```powershell
.\tools\instalar-inicio.ps1
```

Si Vidrio se cierra o falla, la barra de tareas de Windows vuelve a aparecer.

## Datos de Claude

Los límites de uso se leen de un pequeño servicio local (`127.0.0.1:47815`) que consulta la API de uso con el inicio de sesión de Claude Code. Vidrio no lee ni guarda credenciales.

## Configuración

Se guarda en `%APPDATA%\vidrio\`:
- `fijadas.txt`: apps fijadas (la primera vez se copian de la barra de tareas).
- `orden.txt`: orden de los iconos.

## Licencia

MIT.
