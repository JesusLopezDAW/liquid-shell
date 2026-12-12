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

## Próximas tareas

1. **Panel de Configuración** (icono de ajustes):
   - activar/desactivar Dynamic Island, CPU/RAM, Claude y otros elementos del dock;
   - comportamiento de la isla con una ventana maximizada: esconderse (lo actual), rayita o siempre visible;
   - cuenta de Claude (estado del inicio de sesión, iniciar/cerrar sesión);
   - modo (claro/oscuro, estilo);
   - **opciones de consumo** (frecuencia de actualización, animaciones, modo ahorro) y **medidor real** de lo que consume liquid-shell (memoria privada, CPU, GPU).
2. **Actualizaciones automáticas**: comprobar GitHub Releases una vez al día, aviso en la isla, notas del parche en Configuración y botón "Actualizar" que descarga y ejecuta el nuevo instalador.
3. ~~Publicar la primera release~~ (hecho: v0.1.0 publicada; las siguientes con GitHub CLI, ver CLAUDE.md).
4. Lo que tiene Seelen y aún no: varios monitores, escritorios virtuales, lanzador de apps (buscador), vista previa de ventanas al pasar el ratón, atajos de teclado, temas, idiomas.
5. Calendario y widgets de escritorio.
6. Animaciones de Mac en el dock (rebote al abrir apps).
7. Reducir el tamaño del instalador (icono de 256 px en PNG dentro del .ico).
8. Renombrar la carpeta local del proyecto de `vidrio` a `liquid-shell`.
9. Pendientes menores: crédito mensual de API (no disponible con el login de Claude Code); Vanguard y apps que no vuelven a registrar su icono de bandeja hasta reiniciarse.
