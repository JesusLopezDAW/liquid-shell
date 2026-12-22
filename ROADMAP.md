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

## Revisión general (v0.2.11, 22 diciembre 2026)

Hecha en la nube y comprobada en un Windows de GitHub (compilar, clippy, pruebas, arranque con capturas). **Falta verla en el PC de casa**, con dos pantallas y tarjeta gráfica de verdad.

- **Tarjeta gráfica reiniciada** (controlador nuevo, cuelgue): el dock vuelve a crear sus dibujos en vez de quedarse congelado; sin GPU usa el dibujo por procesador.
- **Avisos aplazados** (`aplazar` en `src/main.rs`): lo que Windows manda con el dock a medias de otra cosa ya no se pierde (iconos fantasma, clics sin efecto).
- **Menos CPU**: el borde se vigila sin recorrer todas las ventanas 10 veces por segundo, la isla escondida no se anima, los cambios de título no se vuelven a mirar y las cuentas se buscan fuera del hilo de la interfaz.
- **Isla**: el portapapeles lleno ya no se corta, no se queda abierta si el ratón se va sin avisar, "Borrar" vale para todas las pantallas.
- **Dock**: al pulsar una app con varias ventanas trae la última que usaste; con un monitor debajo, el dock escondido ya no aparece en él.
- **Menú del clic derecho** como el de Windows: ventanas, fijados, recientes, tareas de la app, la app con su icono, fijar y cerrar.
- **Codex en la isla** y en Productividad, y sesiones de todas las cuentas visibles. Codex no deja escrito cuándo espera permiso, así que ese aviso solo sale con Claude.
- **Botón de inicio** a la izquierda del dock, separado por una línea (clic derecho, el menú Win+X). Se quita en Configuración.
- **Menú de inicio propio** (`src/dock/inicio.rs`): apps fijadas, todas las apps, archivos recientes, carpetas y bloquear/suspender/reiniciar/apagar. Al escribir busca apps, archivos y acciones, resuelve cuentas y ofrece buscar en el PC o en la web. Con «Menú de inicio propio» apagado en Configuración se abre el de Windows. El buscador (`src/campo.rs`) es un cuadro de texto completo: selección con teclado y ratón, copiar, cortar, pegar, deshacer y saltos por palabras; las flechas y Tab recorren la portada.
- **El dock ya no se esconde al ir hacia él**: los 5 píxeles entre el borde y la cápsula contaban como «fuera»; ahora cuentan, y además espera 0,6 s antes de esconderse (`raton_en_dock`).
- **Clic derecho renovado** (`src/menu.rs`): cabecera con la app, botones de acción, listas en tarjetas, flechas e Intro.
- **Apps de la Store** (Claude, Spotify): ya no salen dos veces cuando se actualizan; se comparan sin la versión de su carpeta (`sin_version` en `src/apps.rs`).
- **Actualizador**: comprueba la huella SHA-256 que publica GitHub antes de abrir el instalador.
- **Pruebas** (`cargo test`) y comprobación automática en cada pull request (`.github/workflows/comprobar.yml`).

### Qué mirar en pantalla

1. **Cursor**: con una ventana maximizada en la segunda pantalla, hacer clic en ella, mover el ratón y pasar de una pantalla a otra.
2. Clic derecho en apps con y sin listas (Chrome, VS Code, Explorador, Discord).
3. Isla: portapapeles con 8 textos, música con una ventana maximizada, sesión de Codex.
4. Dock escondido: sale igual de rápido al llevar el ratón abajo, y la isla arriba.
5. Memoria y CPU en Configuración, frente a la 0.2.8.

## v0.2.13 (en `main`; sin publicar en Releases hasta que Jesus la pruebe)

- **La tecla Windows abre nuestro menú** (`src/tecla_win.rs`) si se pulsa sola; las combinaciones (Win + E, Win + D…) siguen igual. Se quita con un juego delante. Interruptor en Configuración, encendido de serie.
- **Win + 1 a 9** van a las apps del dock (abren, traen o minimizan), por el mismo camino.
- **Color de acento** a elegir entre ocho (`gfx::ACENTOS`), en Configuración › Apariencia.
- **Widgets del escritorio** (`src/dock/widgets.rs`): reloj con el festivo que viene, CPU y RAM, y Claude. Apagados de serie. Van justo encima del escritorio y se arrastran; el tamaño se cambia tirando de la esquina, con el clic derecho o en Configuración. De serie son transparentes y las letras van en blanco o en negro según lo claro que sea el fondo ahí (`src/fondo.rs`); también hay cristal esmerilado y oscuro.
- **Configuración por apartados** (`src/dock/ajustes.rs`, `PAGINAS`): barra lateral con Apariencia, Dock, Inicio, Dynamic Island, Widgets, Claude y cuentas, y Consumo. Lo pidió Jesus: todo junto era un lío.
- **Inglés** (`src/idioma.rs`): el de Windows o a elegir arriba en Configuración. Traduce al dibujar, con una lista; una frase que falte sale en español. El instalador y la ventana para añadir cuentas siguen solo en español.
- **Buscador**: páginas de la Configuración de Windows («auriculares», «desinstalar») y cambio de unidades («10 km a millas») en `src/dock/buscador.rs`.
- **Ratón en el dock**: la rueda cambia el volumen (se ve en la isla; se quita en Configuración) y el botón central abre otra ventana de la app.
- **Consumo**: las cuentas de Claude ocupan una tercera parte y no se repiten si no hay nada nuevo; al cerrar un panel se sueltan su dibujo y los montones de Windows (sin `ClearResources` de Direct2D: con AMD ocupa unos 2 MB más en cada cierre); montón por segmentos (`assets/liquid-shell.manifest`); Direct3D sin hilos propios; el dock solo se repinta con cambios que se ven; los puntos de Claude saltan 8 veces por segundo en vez de 15; con el ratón quieto se mira el borde 3 veces por segundo en vez de 10.

### Qué mirar en pantalla

1. Tecla Windows en las dos pantallas, con una ventana normal y con una de administrador delante (el Administrador de tareas), y después de bloquear con Win + L.
2. Win + E, Win + D, Win + Mayús + S y Win + flechas.
3. La memoria tras un rato de uso (la 0.2.12 llegó a 80 MB a los 11 minutos).
4. Win + 1 a 9 con apps abiertas, cerradas y minimizadas.
5. Los widgets: encenderlos, moverlos a la segunda pantalla, cambiarles el tamaño, los tres cristales, Win + D y volver, y reiniciar.
6. Los colores de acento con el tema claro, y Configuración en inglés.
7. Rueda sobre el dock y la isla, y botón central en una app.

## v0.2.12 (publicada el 22 de diciembre)

- **Carpetas en cascada** (`src/cascada.rs`): al parar un archivo arrastrado sobre una carpeta del escritorio o del Explorador sale un menú con sus subcarpetas, y cada una abre las suyas. El dock solo detecta el arrastre; los menús los pone un ayudante (`--cascada`) sin permisos de administrador, porque Windows no deja soltar archivos del Explorador en un programa elevado. Se cierra al soltar.
- **Arrastrar sobre el dock**: al parar un archivo medio segundo sobre una app abierta sale su ventana, para soltarlo en ella.
- **Atajo Alt + Espacio** para el menú de inicio propio. Apagado de serie, porque en Windows abre el menú de la ventana. Con un juego delante se suelta.
- **Escritorios virtuales** (`src/escritorios.rs`): con dos o más sale un botón en el dock con el número y un punto por cada uno; pulsar pasa al siguiente y el clic derecho los lista, crea o cierra. Se leen del registro, con un hilo dormido que espera al cambio.
- **Calendario** (`src/dock/calendario.rs`): al pulsar el reloj sale el mes, con los festivos nacionales, el número de semana y lo que falta para el día elegido. Abajo, un botón abre las notificaciones de Windows. Con el clic derecho del reloj se vuelve al de Windows.
- **Instalador más pequeño**: el icono de 256 px va en PNG.

### Qué mirar en pantalla

1. Arrastrar un archivo sobre una carpeta, en el escritorio y en el Explorador, también en la segunda pantalla y copiando con Ctrl.
2. Crear un segundo escritorio (Win+Ctrl+D) y cambiar con el botón del dock.
3. El reloj: cambiar de mes con la rueda y abrir las notificaciones.
4. Alt + Espacio, después de activarlo en Configuración.

## Pendiente (en orden)

1. **Cursor congelado en la segunda pantalla**: por confirmar con unos días de uso. La foto de Jesus (22 dic) enseña dos flechas: la de la segunda pantalla se queda dibujada y quieta, y el ratón sigue funcionando sin verse allí. Hipótesis: el [fallo del controlador de AMD](https://github.com/GPUOpen-Drivers/AMD-Gfx-Drivers/issues/123) (desde la 26.9.2, también con RX 9070 XT) cuando una ventana ocupa la pantalla entera; al esconder la barra de Windows, una maximizada la ocupa, y en su segunda pantalla no había nada nuestro encima. Arreglo: una línea de 1 píxel casi invisible en cada pantalla (`src/linea.rs`). Con una línea de prueba le fue bien. No lo arregló darle el foco a la ventana después de restaurarla (0.2.9 y 0.2.10). Descartado: nuestros cursores, AttachThreadInput, teclas simuladas, SwitchToThisWindow(true). Un vídeo o juego a pantalla completa sigue expuesto al fallo de AMD: ahí la línea se esconde. Si vuelve, siguiente paso: actualizar el controlador o desactivar MPO, siempre preguntándole antes.
2. **Menú de inicio propio**: hecho, falta que lo pruebe Jesus y ajustar lo que pida.
3. Medir el consumo con calma en su PC (el 15 de diciembre: ~64-67 MB y 0,2-0,5 % de CPU). La 0.2.11, una hora el 22 de diciembre: 71-75 MB sin subida continua y 0,5 % de un núcleo en reposo. La 0.2.12, 60 MB al arrancar y 80 a los 11 minutos de uso. La noche del 22, abriendo y cerrando 30 paneles con una sola pantalla de 1920×1080: la 0.2.12 pasa de 66 a 76 MB y la 0.2.13, de 53 a 67. Unos 26 MB son memoria de vídeo que reserva el controlador al arrancar. El primer arranque de cada versión gasta unos 25 MB más. Falta medirlo con las dos pantallas. El Windows de GitHub dibuja por software: la memoria de vídeo hay que medirla en un PC con tarjeta.
4. Eventos en el calendario (falta decidir de qué cuenta).
5. Inglés en el instalador.
6. Pendientes menores: crédito mensual de API (no disponible con el login de Claude Code); Vanguard y apps que no vuelven a registrar su icono de bandeja hasta reiniciarse.
