---
name: aukin-mcp
description: Ver y editar la canción abierta en Aukin DAW mediante su servidor MCP (aukin-mcp) o su API local (aukinctl). Usar cuando el usuario pida cargar pistas, reproducir, mezclar, poner marcadores o bucle, ajustar tempo, click o compás, detectar pulsos o editar clips en Aukin, en una canción o archivo .aukin.
metadata:
  version: "1.3.0"
---

# Aukin DAW por MCP

`aukin-mcp` traduce cada herramienta a la API local de la app (`127.0.0.1:8731`). Solo actúa sobre
la canción **abierta**; lo que haces se ve al instante en la pantalla del usuario.

## Conexión

La app debe estar abierta con «Control» activado en Preferencias (o `aukin-daw --control`).

```
claude mcp add aukin -- "%LOCALAPPDATA%\Programs\Aukin DAW\aukin-mcp.exe"
```

Desde el repo, sin instalar: `target\release\aukin-mcp.exe`. Sin MCP, los mismos comandos sirven con
`aukinctl`: `aukinctl status`, `aukinctl mute track=1 on=true`.

## Antes de tocar nada

1. Llama `status`: nombre de la canción, tempo, `first_beat`, `click`, `count_in`, cantidad de
   pulsos del mapa (`beats`), marcadores, pistas con sus clips y si está sonando.
2. Comprueba que sea la canción que el usuario dice. Puede haber cambiado de una petición a otra.
3. Si `playing` es `true`, puede haber un show en curso: no detengas, no cambies de canción ni
   muevas el cursor sin que te lo pidan.

Pistas, clips y marcadores se numeran desde 0; los marcadores van en orden de tiempo. Las
posiciones son segundos. Los números cambian al borrar: borra de la última a la primera y vuelve a
leer `status`.

## Herramientas

| Para | Herramientas |
|---|---|
| Transporte | `play` `pause` `toggle` `stop` `seek` `marker` `loop` `next_song` `previous_song` `song` |
| Mezcla | `mute` `solo` `volume` (dB, -60 a 6) `set_track` (nombre, salida, paneo) |
| Tono | `set_transpose` (semitonos, -6 a 6); `set_track changes_pitch=` |
| Efectos y voz | `set_effects` (eq, compressor, chorus, delay, reverb) `set_autotune` |
| Tempo y click | `set_tempo` `set_first_beat` `set_click` `set_beats` `detect_beats` |
| Secciones | `add_marker` `rename_marker` `move_marker` `delete_marker` `set_loop` `clear_loop` |
| Clips y pistas | `add_audio` `set_clip` `split_clip` `duplicate_clip` `delete_clip` `delete_track` |
| Vista e historial | `select` `view` (`fit=true`) `undo` `redo` |

## Lo que no se puede

- **Guardar:** no hay comando. Pídele al usuario Ctrl+S y dile que lo hecho no está guardado.
- **Abrir archivos o crear canciones** por MCP. `aukinctl open path=...` existe solo en la API.
- **Editar en modo En vivo** o mientras el usuario arrastra algo: se rechaza; reintenta después.
- **Responder con un diálogo abierto** (guardar, abrir): la app contesta «La ventana no respondió a
  tiempo». No la cierres; pide al usuario que atienda el diálogo.
- **Escuchar.** No des por buena una sincronía o una mezcla: pide que lo confirmen de oído.

## Operaciones que terminan después

`add_audio`, `detect_beats` y `set_transpose` responden antes de terminar.

- `add_audio` (wav, mp3, flac, ogg, mogg): una sola importación a la vez. Tras cada una, repite
  `status` hasta que aparezca la pista nueva; `loading` por sí solo no basta. Si responde «Ya se
  está importando», reintenta. Un `.mogg` crea varias pistas «canal N»: renómbralas y ajusta el
  paneo. Solo se abren los no cifrados.
- `set_transpose`: espera a que `status` muestre `changing_pitch: false`; antes, `play` se rechaza.
  Batería, click y guía no cambian por sí solas: revisa `changes_pitch` de cada pista, sobre todo
  en las que vienen de un `.mogg` («canal N»), que no se reconocen por nombre.
- `detect_beats`: repite `status` hasta que `song.beats` sea mayor que 0. Si falla, el motivo solo
  aparece en la barra de estado de la app.

Antes de importar, mira qué hay en la carpeta: puede haber demos, acapellas u otras tomas que no
van sincronizadas con el resto. Prefiere un multitrack completo de una misma toma.

## Efectos y autotune

- `set_effects` cambia solo los campos que mandas: `{"track": 6, "chorus": {"on": true, "mix": 0.4}}`.
  `status` muestra `effects` y `autotune` de cada pista. Son en tiempo real.
- `set_autotune` es para una voz sola (no mezclas ni acordes). Pide la tonalidad de la canción o
  usa `scale: "chromatic"`; `key` va de 0 (Do) a 11 (Si). Se calcula en segundo plano: espera
  `changing_pitch: false` antes de `play`.
- Las herramientas externas del menú no se pueden ejecutar desde la API.

## Tempo, compás 1 y click

- Grabación con click: `set_tempo`, `set_first_beat` en el primer tiempo y `set_click on=true`.
- Sin click (tempo que se mueve): `detect_beats`. Sin `track` usa todo lo que suena (funciona mejor
  que una pista sola). También fija `beats_per_bar` y `first_beat`, pisando lo que hubiera.
- Con mapa, `set_tempo bpm` no tiene efecto; `set_beats beats=[]` vuelve al tempo fijo.
- El detector iguala los pasajes a la mitad o al doble al pulso de la mayoría de la canción, así que
  una canción entera puede quedar a la mitad o al doble de lo esperado. Contrasta `bpm` con lo que
  se sabe de ella; para corregir, genera tú los pulsos con `set_beats` (intercala o salta los de
  `.aukin`). Repetir `detect_beats` da el mismo resultado.
- El acento cae en el compás 1: se mueve con `set_first_beat`. Compases de 3 tiempos:
  `set_tempo beats_per_bar=3`.
- El click sale por la salida «Click» y no tiene volumen propio: si no se oye, baja las pistas.

## Al terminar

Di qué cambiaste, que falta guardar y qué queda por confirmar de oído. Cada cambio es un paso de
`undo` (o Ctrl+Z del usuario).

## Datos de la canción

`set_info` cambia artista, álbum, autor, año, `song_key`, `tuning_hz`, `instrument_tuning`, capo, letra
y notas. `detect_key` calcula tonalidad y La de referencia; el resultado aparece en `status` (`song.info`).
La tonalidad es una estimación: si el mensaje dice que es dudosa, avisa al usuario.
