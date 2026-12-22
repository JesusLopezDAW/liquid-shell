# liquid-shell · guía para Claude

Shell nativo para Windows 11 (dock de cristal, Dynamic Island, centro de control, paneles de Claude) escrito en Rust. Autor y marca: **JESUS LOPEZ DEV** (GitHub `JesusLopezDAW/liquid-shell`). El proyecto se llamó "Vidrio" al principio: en algún PC la carpeta local aún se llama `Desktop\PROYECTOS\vidrio`.

Lee también `ROADMAP.md` (hecho y próximas tareas), `README.md` y `CONTRIBUTING.md` (mapa del código y normas).

## Cómo trabajar con el usuario

- **Todo en español**: interfaz, comentarios, mensajes de commit y respuestas.
- **Consumo mínimo ante todo** (~57 MB privados, CPU ~0 % en reposo): nada de temporizadores rápidos sin animación; redibujar solo cuando algo cambia; medir antes y después.
- **Estilo Apple "Liquid Glass"**: cristal ahumado, rejilla de 4 px, márgenes generosos, elementos uniformes, animaciones suaves. Comprobar con capturas ampliadas antes de dar algo por bueno.
- **Problemas conocidos = aviso amable con su solución**, nunca un "fallo" genérico.
- Le gusta poder configurarlo todo: las opciones de comportamiento van al panel de Configuración.
- No le gustó el temporizador "Enfoque" (se quitó).

## Compilar, probar e instalar

```powershell
cargo build --release                      # liquid-shell.exe
.\tools\empaquetar.ps1                     # dist\liquid-shell-setup.exe (instalador con el exe dentro)
```

- La versión instalada vive en `%LOCALAPPDATA%\Programs\liquid-shell` y arranca **elevada** con la tarea programada `\liquid-shell\liquid-shell`. Para actualizarla: abrir `dist\liquid-shell-setup.exe` (pide UAC al usuario) y pulsar Actualizar; cierra la versión en marcha y la sustituye.
- Para probar con clics simulados: cerrar la instalada y lanzar `target\release\liquid-shell.exe` **sin elevar** (Windows bloquea la entrada simulada hacia procesos elevados). Al acabar, volver a la instalada (`schtasks /run /tn "\liquid-shell\liquid-shell"`).
- `liquid-shell.exe --uso-json archivo.json` vuelca los datos de uso de Claude; `--quit` cierra la instancia; `--keep-taskbar` no oculta la barra de Windows; `--cursor archivo.txt` apunta un minuto el estado del cursor y del foco.
- Desde la nube (Linux) se revisa con `cargo clippy --release --all-targets --target x86_64-pc-windows-msvc`; cada pull request se compila, prueba y abre en un Windows de GitHub, que deja capturas y el instalador como descargas de la ejecución.
- La memoria de vídeo solo se mide en un PC con tarjeta: el Windows de GitHub dibuja por software y no enseña lo que retiene el controlador. No usar `ID2D1Device::ClearResources`: con AMD pierde unos 2 MB en cada llamada.
- Una opción nueva va en su apartado de la Configuración (`PAGINAS` en `src/dock/ajustes.rs`) y cada texto nuevo, con su inglés en `src/idioma.rs`.
- Cambios en HKCU o en `%APPDATA%`/`%LOCALAPPDATA%` hechos desde las herramientas de Claude pueden ir a una copia privada de la app: hacerlos con scripts `.ps1` lanzados en la terminal del usuario. PowerShell 5.1 necesita los `.ps1` en UTF-8 **con BOM** si llevan acentos.

## Seguir en otro PC

Jesus trabaja desde más de un PC: lo que no esté en GitHub no existe para el siguiente.

1. Sin copia del proyecto: `git clone https://github.com/JesusLopezDAW/liquid-shell`. Con copia: `git status` (si hay cambios sin subir, a una rama antes de nada) y `git switch main; git pull`.
2. Compilar: `.\instalar.ps1` pone Rust y las herramientas de Visual Studio si faltan, compila y abre el instalador (cerrarlo si no se quiere instalar ahí); el resto, en «Compilar, probar e instalar».
3. Por dónde va: la última versión y «Pendiente» en `ROADMAP.md`. Medir memoria o mirar el cursor: `tools/medir/LEEME.md`.
4. Al terminar: commit, subir la rama y `ROADMAP.md` al día.

No viajan con el código: los ajustes de liquid-shell (apps fijadas, orden y opciones, en `%APPDATA%\liquid-shell`), las cuentas de Claude y la versión instalada. Son de cada PC.

## Publicar versiones

GitHub CLI está instalado y con la sesión del usuario:

1. Subir `version` en `Cargo.toml` y en `instalador/Cargo.toml`.
2. `.\tools\empaquetar.ps1`
3. `& "C:\Program Files\GitHub CLI\gh.exe" release create vX.Y.Z dist\liquid-shell-setup.exe --title "liquid-shell X.Y.Z" --notes-file notas.md`

Los commits llevan al final: `Co-Authored-By: Claude <noreply@anthropic.com>` (según la versión de Claude que trabaje).

## Datos de Claude

`src/usage.rs` calcula todo dentro del programa (sin servicios aparte):
- transcripciones de Claude Code `~/.claude/projects/**/*.jsonl`, leídas de forma incremental;
- límites: `GET https://api.anthropic.com/api/oauth/usage?cedar_ember=1` con `Authorization: Bearer <accessToken de ~/.claude/.credentials.json>` y `anthropic-beta: oauth-2025-04-20`; como mucho cada 5 min (Anthropic admite ~30/h por login; si no, 429);
- renueva el token cuando caduca (POST `/v1/oauth/token` en console.anthropic.com o platform.claude.com) y lo guarda en el mismo archivo;
- últimos límites buenos en `%APPDATA%\liquid-shell\ultimos_limites.json`.
- **Nunca imprimir ni registrar el token.** El crédito mensual de API no se puede obtener con este login.

## Próximo

Ver «Pendiente» en `ROADMAP.md`.
