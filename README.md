# Vidrio

Shell ligero y nativo para Windows 11, escrito en Rust. Dock flotante con cristal real
(desenfoque de DWM), widgets propios y panel de uso de Claude. Sustituye a Seelen UI con
el mínimo consumo posible.

## Objetivos

- **Consumo:** 20–40 MB de RAM y CPU ~0 % en reposo (Seelen: ~1 GB entre su proceso y WebView2).
- **Nativo:** Win32 + Direct2D/DirectComposition mediante el crate `windows`. Sin navegador embebido.
- **Un solo proceso**, un hilo de interfaz con su bucle de mensajes; los datos lentos (red, Anthropic) en hilos aparte.
- **Configurable** con un archivo de texto (`%APPDATA%\vidrio\config.toml`).

## Fases

1. **Dock**: apps fijadas y abiertas, iconos, clic para abrir/enfocar/minimizar, indicador de app activa,
   ocultar la barra de Windows (y restaurarla siempre al salir), cristal y animaciones.
2. **Widgets**: reloj, CPU/RAM (dos anillos), límites de Claude (sesión 5 h / semana) leídos directamente en Rust.
3. **Paneles**: uso de Claude, centro de control (volumen, red, brillo), calendario.
4. **Bandeja del sistema y notificaciones.**

## Referencia

`..\_referencias\Seelen-UI` (AGPL-3.0) se usa para estudiar cómo resuelve cada problema de Win32.
El código de Vidrio se escribe desde cero; si se copia código de Seelen, el proyecto pasa a ser AGPL-3.0.

## Compilar

```powershell
cargo build --release
```
