# Contribuir a liquid-shell

¡Gracias por querer mejorarlo! Todas las propuestas se revisan antes de aceptarse, y cualquier ayuda cuenta: una idea, un fallo bien descrito o código.

## Ideas y fallos

- **Propuesta**: usa la plantilla [Propuesta](https://github.com/JesusLopezDAW/liquid-shell/issues/new?template=propuesta.md). Cuenta el problema que resuelve antes que la solución.
- **Fallo**: usa la plantilla [Fallo](https://github.com/JesusLopezDAW/liquid-shell/issues/new?template=fallo.md) con los pasos para reproducirlo, una captura si es visual, tu versión de Windows (`winver`) y la escala de pantalla.
- Busca antes si ya existe una issue parecida: puedes sumarte con un 👍.

## Preparar el entorno

1. Windows 11 y [Rust](https://rustup.rs) con las herramientas de compilación de Visual Studio (`instalar.ps1` las instala con winget si faltan).
2. Clona tu fork y compila:

```powershell
cargo build --release
.\target\release\liquid-shell.exe --keep-taskbar   # prueba sin ocultar la barra de Windows
.\target\release\liquid-shell.exe --quit           # cerrarlo
.\tools\empaquetar.ps1                             # crea dist\liquid-shell-setup.exe
```

Consejos:
- Si tienes liquid-shell instalado, ciérralo antes de probar tu versión (clic derecho en el reloj del dock › Salir).
- La versión instalada corre como administrador; para probar con clics automáticos lanza tu compilación **sin** elevar (Windows bloquea la entrada simulada hacia procesos elevados).
- `liquid-shell.exe --uso-json archivo.json` guarda los datos de uso de Claude para revisarlos.
- `liquid-shell.exe --cursor archivo.txt` apunta durante un minuto el estado del cursor y del foco (sin títulos de ventanas).
- `cargo test` pasa las pruebas y `tools\probar-arranque.ps1` abre el programa, lo usa y hace capturas; las dos se ejecutan solas en cada pull request.

## Mapa del código

| Carpeta / archivo | Qué hace |
|---|---|
| `src/main.rs` | Arranque, bucle de mensajes y eventos de ventanas |
| `src/dock.rs` | Dock: disposición, dibujo, ratón, paneles (Claude, Productividad, centro de control) |
| `src/dock/island.rs` | Dynamic Island |
| `src/usage.rs`, `src/claude.rs` | Uso y límites de Claude |
| `src/activity.rs` | Sesiones de Claude Code y Codex, micrófono/cámara |
| `src/dock/inicio.rs`, `src/campo.rs` | Menú de inicio propio y su cuadro de texto |
| `src/cascada.rs` | Carpetas en cascada al arrastrar un archivo |
| `src/escritorios.rs` | Escritorios virtuales |
| `src/tecla_win.rs` | La tecla Windows abre nuestro menú de inicio; Win + 1 a 9, las apps del dock |
| `src/dock/widgets.rs` | Widgets del escritorio |
| `src/fondo.rs` | Lo claro que es el fondo de escritorio en cada sitio, para los widgets |
| `src/dock/buscador.rs` | Páginas de Configuración y unidades del buscador |
| `src/idioma.rs` | Textos en inglés: una frase nueva en la interfaz lleva aquí su traducción |
| `src/tray.rs` | Bandeja del sistema (ventana `Shell_TrayWnd` propia que reenvía a explorer) |
| `src/media.rs`, `src/audio.rs`, `src/control.rs` | Música, sonido y centro de control |
| `src/glasswin.rs`, `src/gfx.rs` | Cristal (Windows.UI.Composition) y dibujo (Direct2D) |
| `instalador/` | Instalador gráfico (lleva dentro el programa compilado) |
| `tools/` | Empaquetado, cursores e icono |

## Normas del proyecto

- **Consumo mínimo**: nada de temporizadores rápidos si no hay animación; redibujar solo cuando algo cambia. Si añades algo, mide memoria y CPU antes y después.
- **Interfaz en español**, con los textos claros y cortos.
- **Estilo coherente**: cristal, rejilla de 4 px, radios y colores como el resto de paneles; nada apiñado.
- **Errores amables**: si un problema es conocido y tiene solución, se explica con su arreglo, no como «fallo».
- Comentarios en español explicando el *porqué*, no el *qué*.

## Pull requests

1. Una rama por cambio, con nombre claro (`isla-calendario`, `arreglo-bandeja`).
2. Comprueba que `cargo build --release` y `cargo clippy --release` no dan avisos y que `cargo test` pasa.
3. Explica qué cambia y por qué, y añade capturas o un vídeo si toca la interfaz.
4. Enlaza la issue que resuelve (`Cierra #12`).

Las reviso todas; puede que pida ajustes antes de aceptarla.
