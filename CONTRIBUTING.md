# Cómo contribuir a liquid-shell

¡Gracias por querer mejorarlo! Todas las propuestas se revisan antes de aceptarse.

## Ideas y fallos

Abre un [issue](https://github.com/JesusLopezDAW/liquid-shell/issues) con:
- qué hiciste, qué esperabas y qué pasó;
- una captura o vídeo si es algo visual;
- tu versión de Windows (`winver`) y la escala de pantalla.

## Cambios en el código

1. Haz un fork y crea una rama con un nombre claro (`isla-calendario`, `arreglo-bandeja`...).
2. Compila y prueba: `cargo build --release` y `.\target\release\liquid-shell.exe --keep-taskbar`.
3. Sigue el estilo del proyecto:
   - textos de la interfaz y comentarios en español;
   - nada de temporizadores rápidos si no hay animación (el consumo importa);
   - estilo visual coherente: cristal, rejilla de 4 px, colores del resto de paneles.
4. Abre una pull request explicando qué cambia y por qué, con capturas si toca la interfaz.

## Estructura

Mira la sección *Desarrollo* del [README](README.md) para saber dónde está cada cosa.
