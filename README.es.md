# Aukin DAW

[English](README.md) · **Español**

DAW simple para tocar en vivo con pistas, escrito en Rust (egui + cpal). Hoy: Windows.

![Vista de edición: línea de tiempo, marcadores y mezclador](docs/screenshots/edit.png)

![Vista en vivo: playlist, controles grandes y saltos a secciones](docs/screenshots/live.png)

```
cargo run --release                    # abrir la app
cargo run --release -- cancion.aukin   # abrir una canción
cargo run --release -- --control       # con la API local activa
cargo run --example dispositivos       # canales que ofrece cada salida
cargo test
```

Ejecutables en `target/release`: `aukin-daw.exe` (la app) y `aukinctl.exe` (cliente de la API).

## Datos de la canción

**Herramientas → Datos de la canción…** guarda en el `.aukin` artista, álbum, autor, año, tonalidad,
frecuencia del La, afinación, capo, notas y letra. **Detectar tonalidad y afinación** las calcula a
partir de las pistas con notas (sin batería ni voces). La tonalidad es una estimación: revísala. Si la nota más grave de la guitarra lo deja claro,
también sugiere la afinación de las cuerdas.

## Uso

- **Editar:** línea de tiempo con cuadrícula en compases o en tiempo, imán, mezclador y deshacer.
  Tempo y compás de cada canción en la barra de transporte.
  - Los clips se mueven arrastrando, se recortan desde sus bordes y se dividen con `S`.
  - **Marcadores** de sección: `K` en el cursor, o doble clic en la fila de marcadores.
    Clic salta, arrastrar mueve, clic derecho renombra o borra.
  - **Bucle:** arrastra con el botón derecho sobre la regla (clic derecho lo quita) y activa con `L`.
- **En vivo:** playlist, controles grandes, saltos a marcadores y bucle, también sonando.
  Mientras suena no se puede cambiar de canción.
- **Preferencias (Ctrl+,):** audio y búfer, salidas por canal con retraso, interfaz, edición,
  en vivo, control (MIDI y API), archivos y lista de atajos.

- **Importar audio:** WAV, MP3, FLAC, OGG y MOGG sin cifrar. Un `.mogg` se separa en pistas WAV:
  dos canales vecinos parecidos forman un par estéreo y el resto queda en mono (el archivo no
  dice qué instrumento va en cada canal, así que hay que nombrarlas y ajustar el paneo).

- **Tono:** «Tono» sube o baja la canción hasta 6 semitonos sin cambiar la velocidad y queda
  guardado en ella. La batería, el click y la guía no cambian (se reconocen por el nombre o la
  salida); con el tono cambiado, cada pista del mezclador tiene una casilla «Tono» para elegir.
  Se calcula al elegirlo o al abrir la canción, tarda unos segundos y mientras tanto Play espera.
  Usa [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch) (MIT).

- **Click y cuenta:** «1 aquí» fija dónde empieza el compás 1, «Click» genera el click por la
  salida «Click» y «Cuenta» agrega compases antes de reproducir.
- **Mapa de pulsos:** para grabaciones sin click, el comando `set_beats` guarda el momento de cada
  pulso; el click, la cuadrícula, el imán y el contador lo siguen sin tocar el audio.
  **Detectar pulsos** lo calcula desde la pista del clip seleccionado o, sin selección, desde
  todo lo que suena, y propone además el compás y dónde empieza. Usa el modelo
  [Beat This!](https://github.com/CPJKU/beat_this) (MIT, incluido en el programa); revisa el
  resultado de oído.

## Efectos y herramientas

El menú **Herramientas** reúne lo que actúa sobre una pista:

- **Efectos de pista** (también con el botón «FX» del mezclador): ecualizador con corte de graves,
  compresor, chorus, delay y reverb, en ese orden y antes del volumen y el paneo. Funcionan en
  tiempo real y se guardan con la canción.
- **Autotune**, para una voz o cualquier instrumento de una nota a la vez: tonalidad, escala (todas
  las notas, mayor o menor), cuánto corregir y en cuánto tiempo (0 ms suena robótico). Igual que el
  cambio de tono, se calcula en segundo plano y Play espera. No toca el audio original.
- **Detectar pulsos**, lo mismo que el botón de la barra.

### Herramientas externas (plugins)

Cualquier programa que lea un WAV y escriba otro puede ser una herramienta. Crea una carpeta con un
`tool.json` dentro de la carpeta de herramientas (Herramientas → «Abrir la carpeta de
herramientas», `%APPDATA%\Aukin DAW\tools`):

```json
{
  "name": "Invertir audio",
  "description": "Se muestra sobre los controles.",
  "command": ["ffmpeg", "-y", "-i", "{input}", "-af", "areverse,volume={volumen}dB", "{output}"],
  "params": [{ "id": "volumen", "label": "Volumen (dB)", "min": -12, "max": 12, "default": 0 }]
}
```

`{input}` es el audio del clip seleccionado (WAV estéreo de 32 bits flotante), `{output}` el WAV que
el programa debe escribir, y cada parámetro se reemplaza por su valor. No pasa por un intérprete de
comandos; un programa que esté dentro de la carpeta de la herramienta gana al del sistema, y se
ejecuta con esa carpeta como directorio de trabajo. El resultado reemplaza el audio del clip
(Ctrl+Z vuelve). Hay un ejemplo en [`docs/tools/invertir`](docs/tools/invertir/tool.json)
(necesita ffmpeg).

Una herramienta es un programa con tus permisos: instala solo las de confianza. Aukin nunca toma
herramientas de una canción o una playlist, y la API y el MCP no pueden ejecutarlas.

Todavía no hay soporte para plugins VST ni CLAP.

## Cerrar y actualizar

- Si hay cambios sin guardar, al salir o cambiar de canción se ofrece guardarlos.
- **Versiones nuevas:** al abrir, Aukin consulta los releases de GitHub. La copia instalada
  descarga el instalador, comprueba su suma SHA-256 y lo ejecuta al cerrar la app; «Instalar y
  reiniciar» lo hace al momento. Nunca instala con la app abierta, ni si hay otra ventana de
  Aukin, ni muestra el aviso en modo En vivo. La versión portátil solo avisa. Se ajusta en
  Preferencias → Archivos.

## Control externo

- **Pedal o teclado MIDI:** Preferencias → Control → «Aprender» y tocar el pedal. Acciones:
  reproducir/pausar, detener, inicio, canción siguiente/anterior, marcador siguiente/anterior y bucle.
  Cambiar de canción solo funciona detenido y sin cambios sin guardar.
- **API local** (`127.0.0.1:8731`, solo este equipo): una línea JSON por comando. Se activa con
  `--control`, `--control=PUERTO` o en Preferencias.

```
aukinctl list                      # todos los comandos
aukinctl status
aukinctl play
aukinctl seek seconds=12.5
aukinctl marker name=Coro
aukinctl mute track=1 on=true
aukinctl '{"cmd":"volume","track":0,"db":-6}'
```

Los comandos y campos desconocidos se rechazan con un mensaje. Si no hay app escuchando,
`aukinctl` explica cómo arrancarla. Una petición que no empiece con `{` (por ejemplo, de un navegador)
se desconecta sin ejecutar nada.

## Archivos

- `.aukin`: una canción con sus audios (ZIP). Guarda tempo, marcadores, bucle y recortes.
- `.aukinset`: playlist con todas sus canciones (ZIP). Al importarla, las canciones
  se copian a `%APPDATA%\Aukin DAW\playlists`.
- Las rutas dentro de esa carpeta se guardan relativas, así que la playlist sigue funcionando
  si la carpeta cambia de lugar.
- **Copias de respaldo** en `%APPDATA%\Aukin DAW\backups`: automáticas (cada 5 minutos si hay
  cambios, configurable) y la versión anterior de cada guardado. Se conservan las últimas 30.
  Archivo → Abrir copia de respaldo.

Las asignaciones de canales y sus retrasos se guardan en cada equipo, no en la canción.
Si una pista apunta a un canal que el equipo no tiene, se silencia y la app avisa.

## Pendiente

Android (prueba de varias salidas), iPad, interfaces que solo entregan sus salidas por ASIO,
fundidos en los bordes de los clips, MIDI en Android.

## Conectar una IA (MCP)

`aukin-mcp` es un servidor MCP que deja a una IA ver y editar la canción abierta: lo que pide aparece al instante en la pantalla del usuario. Traduce cada herramienta a la API local, así que el DAW debe estar abierto con `--control` (o «Control» activado en Preferencias).

```
claude mcp add aukin -- C:\ruta\a\aukin-mcp.exe
```

- **Qué puede hacer:** todo el transporte, y editar tempo, marcadores, bucle, pistas (nombre, salida, paneo, volumen), clips (mover, recortar, dividir, duplicar, borrar), importar audio, deshacer y rehacer, resaltar un clip y cambiar el zoom.
- **Seguridad:** solo escucha en `127.0.0.1`. No expone `open` (abrir archivos por ruta). En modo En vivo rechaza toda edición y solo deja el transporte. Rechaza también las ediciones mientras el usuario arrastra algo.
- **Control del usuario:** cada cambio de la IA es un paso de deshacer (Ctrl+Z) y la barra de estado dice «IA: …».
- **Otro puerto:** `aukin-mcp --port 9000` o la variable `AUKIN_PORT`.

## Instalar

Desde la página de *Releases* del repositorio:

- **`Aukin-DAW-X.Y.Z-setup.exe`**: instalador. Por defecto se instala solo para tu usuario (no pide administrador), crea el acceso en el menú Inicio y, si quieres, asocia los archivos `.aukin`. Los ajustes, la playlist y los respaldos viven en `%APPDATA%\Aukin DAW` y no se borran al desinstalar.
- **`Aukin-DAW-X.Y.Z-windows-portable.zip`**: lo mismo sin instalar; descomprime y ejecuta `aukin-daw.exe`.
- **`SHA256SUMS.txt`**: sumas para verificar las descargas.

Los ejecutables no están firmados, así que Windows SmartScreen puede avisar la primera vez («Más información» → «Ejecutar de todos modos»).

## Desarrollo y publicación

```
cargo test                                   # pruebas
cargo clippy --all-targets -- -D warnings    # lo mismo que exige el CI
cargo fmt --all
iscc installer\aukin-daw.iss /DAppVersion=0.1.0   # instalador local (necesita Inno Setup 6)
```

- **CI** (`.github/workflows/ci.yml`): en cada push y pull request revisa formato, clippy, pruebas y compila en release.
- **Release** (`.github/workflows/release.yml`): sube la versión en `Cargo.toml`, haz commit y empuja una etiqueta igual, por ejemplo `git tag v0.2.0 && git push origin v0.2.0`. El flujo compila, genera el instalador, el ZIP y las sumas, y crea el release. Una etiqueta con guion (`v0.2.0-beta1`) se marca como versión preliminar. Desde la pestaña *Actions* se puede lanzar a mano para probar: deja los archivos como artefactos sin publicar nada.
- **Dependabot** propone cada semana actualizaciones de dependencias y de acciones.

## Licencia

El código de Aukin DAW está bajo la [licencia MIT](LICENSE). Incluye el modelo de pulsos de
[Beat This!](https://github.com/CPJKU/beat_this) (MIT) y Signalsmith Stretch (MIT).

El modelo de tonalidad de [madmom](https://github.com/CPJKU/madmom_models) **no viene incluido**: se
descarga aparte desde **Datos de la canción** y tiene licencia
[CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/), que no permite uso comercial.
Sus autores son Filip Korzeniowski y Gerhard Widmer (Universidad Johannes Kepler de Linz).
