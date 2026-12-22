# Herramientas de medición

Scripts de PowerShell usados en un PC con tarjeta AMD para medir la memoria y estudiar el cursor congelado. Se han adaptado para que sirvan en cualquier PC.

| Script | Para qué sirve | Versión adaptada |
|---|---|---|
| `snap.ps1` | Desglose de la memoria de un proceso. Solo lee. | Probada |
| `medver.ps1` | Abre y cierra los paneles y apunta la memoria tras cada paso. Mueve el ratón: usarlo con el PC libre. | Solo la sintaxis |
| `ventanas.ps1` | Dos ventanas de prueba, para las vistas previas del dock. | Solo la sintaxis |
| `cur.ps1` | Estado del cursor y de las ventanas de una pantalla. Solo lee. La salida nombra los programas abiertos: no publicarla. | Probada |
| `tira.ps1` | Tira invisible de 1 px, la prueba de la que salió `src/linea.rs`. | Solo la sintaxis |

## Lecciones

- Lo que lanza liquid-shell queda dentro del «trabajo» de su tarea programada y puede morir con él. Por eso el instalador se lanza con `CREATE_BREAKAWAY_FROM_JOB`.
- Se sale con `TerminateProcess` porque liberar Direct2D durante el cierre fallaba con APPCRASH 0x87A.
- GitHub guarda en caché cuál es la última versión: para probar una actualización, reiniciar liquid-shell alrededor de 1 minuto después de publicar.
- La versión que se lee en HKCU (`DisplayVersion`) desde las herramientas de Claude puede ser una copia antigua. Fiarse de `%TEMP%\liquid-shell-instalacion.log`.
- Para medir memoria, descartar los dos primeros arranques de cada exe: el primero gasta unos 25 MB más y el segundo a veces aún sale alto.
- Para abrir paneles desde un script hace falta antes un clic real (`SendInput`) en el dock. Con mensajes simulados Windows no les da el foco y se cierran solos.
- Desactivar la tarea de arranque (`schtasks /change /disable`) pide permisos de administrador.
