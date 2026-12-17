# Aukin DAW

DAW simple para tocar en vivo con pistas, escrito en Rust (egui + cpal). Hoy: Windows.

```
cargo run --release                    # abrir la app
cargo run --release -- cancion.aukin   # abrir una canción
cargo run --example dispositivos       # canales que ofrece cada salida
cargo test
```

El ejecutable queda en `target/release/aukin-daw.exe`.

## Uso

- **Editar:** línea de tiempo con cuadrícula en compases o en tiempo, imán, mezclador y deshacer.
  El tempo y el compás de cada canción se ajustan en la barra de transporte.
- **Preferencias (Ctrl+,):** audio y búfer, salidas por canal, interfaz, edición, en vivo,
  archivos y lista de atajos.
- **En vivo:** playlist y controles grandes. Mientras suena no se puede cambiar de canción.

## Archivos

- `.aukin`: una canción con sus audios (ZIP).
- `.aukinset`: playlist con todas sus canciones (ZIP). Al importarla, las canciones
  se copian a `%APPDATA%\Aukin DAW\playlists`.

Las asignaciones de canales se guardan en cada equipo, no en la canción.
Si una pista apunta a un canal que el equipo no tiene, se silencia y la app avisa.

## Pendiente

Android (prueba de varias salidas), iPad, interfaces que solo entregan sus salidas
por ASIO, recortar y dividir clips, bucle, marcadores de sección.
