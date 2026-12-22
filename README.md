<div align="center">

<img src="assets/icono.png" width="112" alt="liquid-shell">

# liquid-shell

**El escritorio de Windows 11, en cristal: dock flotante, Dynamic Island y centro de control.**
Nativo, ligero y pensado para trabajar con Claude.

[![Descargar](https://img.shields.io/github/v/release/JesusLopezDAW/liquid-shell?label=descargar&color=E8825A&style=for-the-badge)](https://github.com/JesusLopezDAW/liquid-shell/releases/latest)
[![Estrellas](https://img.shields.io/github/stars/JesusLopezDAW/liquid-shell?color=7AA2F7&style=for-the-badge)](https://github.com/JesusLopezDAW/liquid-shell/stargazers)
[![Licencia MIT](https://img.shields.io/badge/licencia-MIT-5FD68A?style=for-the-badge)](#autor-y-licencia)

**by JESUS LOPEZ DEV**

</div>

---

## Por qué liquid-shell

|                         | liquid-shell                    | Shells hechos con webs (WebView) |
|-------------------------|---------------------------------|----------------------------------|
| Memoria                 | **~57 MB**                      | cientos de MB (~1 GB medido)     |
| CPU en reposo           | **~0 %**                        | variable                         |
| Tecnología              | Rust + Win32 + Direct2D         | navegador incrustado             |
| Dynamic Island          | ✓                               | —                                |
| Uso y límites de Claude | ✓                               | —                                |

Sustituye a la barra de tareas manteniendo lo que hace (apps, ventanas, bandeja, reloj, sonido, notificaciones) y añade lo que le falta. Si se cierra o falla, la barra de Windows vuelve sola.

## Instalación

1. Descarga **`liquid-shell-setup.exe`** de la [última versión](https://github.com/JesusLopezDAW/liquid-shell/releases/latest).
2. Ábrelo, acepta el aviso de administrador y pulsa **Instalar**. Tarda unos segundos.
3. Listo: el dock y la isla aparecen solos y arrancan con Windows.

- No necesita nada más (ni Python, ni Rust, ni runtimes).
- Para ver los límites de tu plan de Claude hay que haber iniciado sesión en [Claude Code](https://claude.com/product/claude-code) una vez; el instalador te ayuda si no.
- Para actualizar, abre el instalador de la versión nueva: detecta la instalada y la sustituye.
- Se desinstala desde **Configuración › Aplicaciones › Aplicaciones instaladas**, y devuelve la barra de tareas y los cursores originales.

## Funciones

### Dock
- Apps fijadas y ventanas abiertas agrupadas por app (también las de la Microsoft Store), con indicador de la activa.
- Magnificación al pasar el ratón, como en macOS. Se esconde cuando una ventana lo tapa.
- Reordena arrastrando; clic derecho para abrir, fijar, cambiar de ventana o cerrar.
- Win + 1 a 9 para ir a cada app, botón central para abrir otra ventana y la rueda para el volumen.
- CPU y RAM en anillos; reloj con calendario y festivos.
- **Menú de inicio propio**: apps, archivos, páginas de la Configuración de Windows, cuentas y cambios de unidades desde un buscador. Se abre con la tecla Windows y, si lo activas en Configuración, con Alt + Espacio.
- **Carpetas en cascada**: para un archivo arrastrado sobre una carpeta y salen sus subcarpetas en menús, como en macOS.
- **Escritorios virtuales**: con dos o más, un botón para ver en cuál estás, cambiar, crear y cerrar.

### Dynamic Island
- **Cerrada**: integrada en el borde superior; muestra a Claude trabajando con el tiempo que lleva, lo que suena (carátula y ecualizador) o tu uso de Claude, con transiciones animadas.
- **Abierta** (ratón encima): música con progreso y controles, límites de Claude, actividad de tus sesiones de Claude Code, micrófono/cámara en uso, historial del portapapeles y captura.
- **Avisos**: canción nueva, «Claude ha terminado», «Claude espera tu permiso», límite cerca, texto copiado, micrófono o cámara en uso.

### Claude
- Límites de sesión (5 h) y semana con barras de color y estimación de cuándo llegas al 100 %.
- **Productividad**: qué sesiones de Claude Code te esperan (permiso o tu respuesta) y cuáles trabajan, con insignia en el dock.
- **Uso detallado**: la semana de tu plan (de reinicio a reinicio), por día o completa, con proyectos y modelos; reparto por producto; restablecimientos gratis.

### Centro de control
Wi-Fi y Bluetooth, lo que suena, modo oscuro, captura, notificaciones, brillo del monitor, sonido con selector de salida y las apps en segundo plano (bandeja) con su clic y su menú.

### Extras
Widgets de escritorio transparentes y del tamaño que quieras (reloj, CPU y RAM, Claude), ocho colores de acento, tema claro u oscuro, español e inglés. Todo se elige en una Configuración por apartados. Cursores estilo Mac (opcionales) e icono y marca propios.

## Privacidad

- Todo se calcula en tu PC. Lo único que sale es la consulta de tus límites a Anthropic, con tu propio inicio de sesión de Claude Code, como mucho una vez cada 5 minutos.
- El portapapeles se guarda solo en memoria y respeta lo que los gestores de contraseñas marcan como privado.
- Sin telemetría.

## Compilar desde el código

Requiere Windows 11 y Rust (edición 2024).

```powershell
git clone https://github.com/JesusLopezDAW/liquid-shell.git
cd liquid-shell
.\instalar.ps1                 # compila y abre el instalador (instala Rust si falta)
```

Más detalles para desarrollar en [CONTRIBUTING.md](CONTRIBUTING.md). Lo que viene después, en [ROADMAP.md](ROADMAP.md).

## Contribuir

¿Te gusta? **Dale una ⭐**: ayuda a que más gente lo encuentre.

- **¿Una idea?** Abre una [propuesta](https://github.com/JesusLopezDAW/liquid-shell/issues/new?template=propuesta.md).
- **¿Algo falla?** Abre un [informe de fallo](https://github.com/JesusLopezDAW/liquid-shell/issues/new?template=fallo.md) (o usa «Avisar del fallo» en el instalador).
- **¿Quieres programarlo tú?** Haz un fork y abre una pull request. Las reviso todas.

## Autor y licencia

Creado por **JESUS LOPEZ DEV** ([@JesusLopezDAW](https://github.com/JesusLopezDAW)). Licencia MIT.
