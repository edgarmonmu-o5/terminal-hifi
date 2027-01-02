# Terminal Hi-Fi 0.18.0 · Versión de prueba

Reproductor de archivos locales con un motor compartido en Rust y C++17. Puedes usar la terminal en Windows y Linux o abrir la ventana de escritorio en Windows.

[Guía de uso, comandos y requisitos](RELEASE.md) · [Versiones y descargas](https://github.com/edgarmonmu-o5/terminal-hifi/releases) · [Estable anterior 0.9.0 para Windows x64](https://github.com/edgarmonmu-o5/terminal-hifi/releases/tag/v0.9.0)

## Capturas de pantalla

**Escritorio en Windows** · Explora tus canciones en el centro y cambia entre portada, cola y letras a la derecha. Haz clic en una captura para ampliarla.

[![Canciones y álbumes con Mar adentro en reproducción, medidores y controles de volumen y salida](docs/capturas/biblioteca.png)](docs/capturas/biblioteca.png)

| Letra sincronizada | Portada ampliada cuando no hay letra |
| :---: | :---: |
| [![La ventana con la línea activa resaltada y el fondo verde de la portada](docs/capturas/letra.png)](docs/capturas/letra.png) | [![Eclipse con la portada centrada sobre un fondo rojo](docs/capturas/portada.png)](docs/capturas/portada.png) |
| **Calendario de escucha** | **Ecualizador de 15 bandas** |
| [![Inicio con días de escucha, racha, tiempo total e historial reciente](docs/capturas/inicio.png)](docs/capturas/inicio.png) | [![Audio y DSP con las ganancias por frecuencia y el preamplificador](docs/capturas/ecualizador.png)](docs/capturas/ecualizador.png) |

<details>
<summary><strong>Modo oscuro y ventana compacta</strong></summary>

| Oscuro con los colores de la portada | Reproducción y volumen en una ventana pequeña |
| :---: | :---: |
| [![Memoria musical en el tema oscuro con Eclipse en reproducción](docs/capturas/oscuro.png)](docs/capturas/oscuro.png) | [![Ventana compacta con menú plegado y volumen en la barra inferior](docs/capturas/compacta.png)](docs/capturas/compacta.png) |

</details>

<details>
<summary><strong>Ver la versión de terminal en Linux</strong></summary>

[![Terminal en Linux con portada, vúmetros estéreo, espectro FFT, ruta de señal y cola](docs/capturas/terminal.png)](docs/capturas/terminal.png)

</details>

*Capturas de WinUI 3 en Windows (0.18.0) y de la terminal en Linux (0.17.1). Se usaron una biblioteca de demostración, estadísticas de ejemplo y una salida de audio virtual.*

## Cómo usar la nueva ventana

- **Ahora suena**, **Cola** y **Letras** comparten el panel derecho. Pulsa la portada para abrir la vista ampliada.
- En **Canciones** y **Álbumes**, haz clic derecho para agregar una pista o un álbum a la cola, reproducirlo a continuación, guardarlo en una playlist o asignarlo a una colección.
- En **Inicio**, cada cuadro representa un día local. Los días sin música quedan vacíos. Los tonos más oscuros indican más tiempo de escucha. Pasa el puntero por un día para ver sus datos.
- En **Configuración → Apariencia** elige **Oscuro** y guarda las preferencias. Los colores de la portada se mantienen con menor intensidad.

## Windows, Bluetooth y volumen

En **Salida → Automático** el reproductor sigue el dispositivo predeterminado de Windows, también al conectar audífonos Bluetooth. La barra refleja el volumen general de esa salida incluso con la reproducción detenida. Moverla cambia también el volumen de otras aplicaciones que usan la misma salida.

Pulsa **Bit-Perfect** debajo de la portada para solicitar acceso exclusivo. El distintivo verde indica cuándo se verificó la ruta digital. Si el dispositivo rechaza el acceso exclusivo, WinUI reintenta en modo compartido con PCM. En exclusivo, un DAC sin control de volumen físico requiere ajustar el nivel fuera del reproductor o desactivar Bit-Perfect. ASIO usa el controlador elegido expresamente.

## Color y reproducción ampliada

WinUI toma el color dominante de la portada para teñir la ventana, los controles y la barra de reproducción. El modo **Azul marino** mantiene el texto blanco y vuelve al fondo inicial al detener la música o cuando falta la portada. Elige Mica o Acrylic y ajusta la transparencia en **Configuración**.

Pulsa la portada o **F12** para ampliarla. Si no hay letra, la portada ocupa el centro. El menú **…** reúne las herramientas de audio y el visualizador. **F11** conserva la pantalla completa.

## Biblioteca y sesión

Pulsa **F2** y escribe `:root D:\Música` o `:root /home/usuario/Música`. Presiona Enter. Escribe para buscar sin distinguir acentos. Abre el menú con `:help` y navega con las flechas. Al salir se conserva la cola y al volver se abre en pausa.

**music-library** conserva el catálogo SQLite con FTS5, géneros, colecciones, playlists, CUE, letras y estadísticas locales. **app-core** gestiona la sesión, la cola y los controles para la terminal y el escritorio. **ffi-c** genera la DLL y sus enlaces C# con csbindgen. El panel WinUI 3 usa Win2D para mostrar las 64 bandas de graves a agudos y los medidores estéreo. El render de **audio-core** sigue separado del catálogo y de la interfaz.

Para comenzar, agrega una raíz en **Inicio**. Abre **Carpetas**, entra a una raíz y elige **+ Carpeta** para crear una carpeta real. **Colecciones** agrupa álbumes sin mover archivos. En **Géneros** puedes seleccionar una categoría o escribirla en el buscador. La guía de atajos está en **Configuración → Ayuda**.

### Verificación

```bash
cargo test --locked --workspace
cargo test --locked --workspace --features audio-core/rt-alloc-check,audio-core/asio
```

Para probar los códecs externos crea una carpeta nueva mediante `python scripts/codec_fixtures.py /tmp/hifi-pruebas` y define THFI_FIXTURES con esa ruta antes de ejecutar las pruebas. Requiere FFmpeg, wavpack y wvunpack. THFI_TEST_IPC=1 habilita la prueba con dos procesos en sistemas que permiten los canales locales.

## Ecualizador de 15 bandas

Abre una pista y pulsa **E** o elige **Audio y DSP**. Arrastra un control vertical, usa la rueda sobre él o selecciona una frecuencia con ← y →. Las flechas ↑ y ↓ cambian el nivel en pasos de 0.5 dB, desde −12 hasta +12 dB. **X** permite comparar con la señal sin ecualizar, **0** restablece la curva y **E** o **Esc** cierra el panel.

| Zona | Frecuencias |
| --- | --- |
| Graves | 25, 40, 63, 100 y 160 Hz |
| Medios | 250, 400, 630, 1000 y 1600 Hz |
| Agudos | 2.5, 4, 6.3, 10 y 16 kHz |

El primer ajuste activa DSP. El modo Bit-Perfect omite la curva y conserva sus valores durante la sesión. Para DSD se usa la conversión a PCM en DSP. La salida DoP se mantiene al margen de los filtros.

Se utilizan filtros de pico en doble precisión después del remuestreo y antes de la cuantización. Cada canal tiene memoria independiente. Los cambios se mezclan durante 10 ms y la protección de picos de muestra ajusta todos los canales por igual. Se omiten bandas a partir de la mitad de la frecuencia de salida. Si la curva está plana y los efectos están desactivados, el ecualizador se omite.

## Inicio rápido

Necesitas Rust 1.94 o posterior y un compilador de C++17. En Windows instala las herramientas de compilación de Visual Studio con la carga de trabajo de C++ y usa Rust MSVC de 64 bits.

### Windows

Para compilar la ventana instala también el SDK de .NET 8, el SDK de Windows, Python 3.11 o posterior y PowerShell 7. Desde la raíz del proyecto ejecuta

```powershell
pwsh -File scripts/build_winui.ps1 -Smoke
.\dist\TerminalHiFi\TerminalHiFi.exe
```

El script compila el motor y la terminal, genera los enlaces C# y publica una carpeta autónoma x64. La opción `-Smoke` abre las vistas con datos aislados. Conserva toda la carpeta. El ejecutable de terminal es `terminal-hifi.exe`. Si prefieres compilar solo la terminal con ASIO usa

```powershell
cargo run --release --locked -p player-tui --features audio-core/asio --bin terminal-hifi
```

En **Audio y DSP** elige la salida automática, un dispositivo WASAPI o un controlador ASIO x64 instalado. Para probar DSD nativo con un DAC compatible, consulta [la guía de comprobación](RELEASE.md#formatos-y-salidas). La ventana anterior se conserva en el código como respaldo y se puede compilar con `cargo build --release -p player-tui --bin terminal-hifi-gui`.

El modo Bit-Perfect delega el volumen al equipo cuando el controlador lo admite. Si aparece bloqueado, elige **DSP 64** para ajustar el volumen digital. El silencio funciona en ambos modos. El volumen digital y el silencio se conservan durante la sesión. Al volver a Bit-Perfect se retira la atenuación digital.

### Linux

En Debian y Ubuntu instala `build-essential pkg-config libasound2-dev`. En Arch y EndeavourOS instala `base-devel pkgconf alsa-lib`. Cierra otras aplicaciones que estén ocupando la salida directa.

```bash
cargo run --release --locked -p player-tui -- --list-devices
cargo run --release --locked -p player-tui -- --device hw:0,0 ~/Música
```

Elige el identificador `hw:` de tu tarjeta en la lista. El valor inicial es `hw:0,0`. El programa solicita acceso directo con frecuencia exacta y desactiva el remuestreo de ALSA. Para una prueba sin bocinas usa `--device null`. Esta salida descarta el audio y nunca se identifica como Bit-Perfect.

### Qué indica la ruta de señal

El indicador Bit-Perfect se calcula a partir de la configuración de salida, frecuencia, precisión y procesamiento. La verificación física del convertidor de audio (DAC) requiere una prueba externa. Que un controlador acepte la frecuencia de la portadora PCM por sí solo no confirma la compatibilidad con DoP. Para equipos sin DoP usa `--dsd-pcm` o el modo DSP. El silencio DoP conserva el reloj y envía el patrón de reposo DSD. El DSP convierte primero los archivos DSD a PCM.

---

## Todas las Funciones del Reproductor

- **Salida Audiófila Bit-Perfect y Control de Hardware**:
  - **WASAPI Modo Exclusivo** en Windows (`EventsExclusive` y `PollingExclusive` con sonda DMA de 35 ms y protección cíclica WaveRT) sin pasar jamás por el mezclador del sistema.
  - Cambio automático de frecuencia de muestreo por pista (`44.1 / 48 / 88.2 / 96 / 176.4 / 192 / 352.8 / 384 kHz`), volumen físico del DAC (`IAudioEndpointVolume`) en modo Bit-Perfect y detección de desconexión de dispositivo (`device_lost`).
  - Salida **ALSA directa (`hw:CARD,DEV`)** en Linux con formatos S16_LE, S24_3LE y S32_LE.
- **Formatos Soportados y DSD Nativo (DSD64 – DSD512)**:
  - **PCM / Lossless / Lossy** (`symphonia` 0.6 con `gapless = true`): **FLAC**, **WAV**, **AIFF**, **ALAC**, **MP3**, **Ogg Vorbis** y **AAC / M4A**.
  - **Sony `.dsf`** y **Philips `.dff` (DSDIFF)**: reproducción por **DoP v1.1** (`0x05`/`0xFA` en 24 bits) y decimación automática **DSD → PCM** directa a la frecuencia nativa del DAC sin remuestreo intermedio (con lectura bufferizada de 256–512 KB, lotes adaptativos e integración directa de bits sin inversión en tiempo real).
- **Núcleo DSP Nativo en C++17 (`thfi_dsp`) y Remuestreo 64-bit**:
  - Modo **Bit-Perfect** (bypass total del DSP) o modo **DSP 64-bit C++** alternables con reapertura de la salida en la posición actual (`[b]`): ganancia en doble precisión (`f64`), protección anti-clipping y **dithering TPDF** a 16/24/32 bits.
  - Decimador FIR paso bajo fase lineal ventana Kaiser (`beta = 8.6`, 512–2048 taps, LUT `float32`, desenrollado 4× y ruta directa intercalada para `.dff`).
  - Remuestreador síncrono de fase lineal **`rubato::Fft<f64>`** (`BlackmanHarris2`) cuando se activa fallback de remuestreo en modo DSP.
- **Arquitectura Tiempo Real Lock-Free e Inmunidad a Ahorro de Energía**:
  - Hilo de render (`thfi-render`) con **cero asignaciones en el heap** (verificable con `--features rt-alloc-check`), cero `Mutex`/`RwLock` y ring buffers SPSC lock-free (`rtrb`).
  - Prioridad multimedia **MMCSS `"Pro Audio"`** en `thfi-render`, **MMCSS `"Audio"`** en `thfi-decode` y desactivación de **`ThreadPowerThrottling` (`EcoQoS`)** en Windows 10/11 para evitar cortes incluso en Ahorro de Energía.
- **True Gapless y Cola de Reproducción Interactiva Navegable**:
  - Precarga en segundo plano (`DualSourcePreloader`, hilo `thfi-preload`) para transiciones **sin pausa** sin reabrir el DAC cuando coincide el formato, o cambio limpio de frecuencia si varía.
  - Panel de **Cola (`Cola`) navegable de arriba a abajo** (`↑`/`↓`, `j`/`k`, `PgUp`/`PgDn`, `Home`/`End`) con scroll persistente (`ListState`) y salto directo a la pista resaltada con `Enter`.
- **ReplayGain 2.0 (EBU R128) y Escáner Asíncrono en Segundo Plano**:
  - Lectura de etiquetas `REPLAYGAIN_*`, modos `Off` / `Pista` / `Álbum` (`[r]`) y preamplificador configurable `[-15.0, +15.0] dB`.
  - Análisis **EBU R128 + True Peak 4×** no bloqueante con `[a]` en el hilo `thfi-rg`, con indicador de progreso en vivo (`[⟳ EBU R128 XX%]`), soporte PCM para `.dsf`/`.dff`, cancelación limpia y caché en sesión.
- **Portada HD 24-bit, Telemetría Visual y Ruta de Señal (Signal Path)**:
  - **Portada fija en Color HD 24-bit** (`▀`/`▌` adaptativo + `Lanczos3`) con recuadro blanco, extracción embebida (`lofty`) y respaldo de carpeta (`cover.*`, `folder.*`, etc.), carga asíncrona (`thfi-cover`) y disco Hi-Fi/SACD cuando falta portada.
  - **Espectro FFT simétrico de 64 bandas** (`20 kHz ◄ 20 Hz ► 20 kHz`) con distribución proporcional uniforme y **Vúmetro estéreo L/R** (RMS + Peak Hold dBFS), ambos con gradiente continuo suave 24-bit RGB.
  - **Metadatos musicales completos** (título, artista, álbum, año, género, nº de pista, bitrate, `DIIN`+`ID3v2` en `.dff`) e inspector **Signal Path** en 4 etapas con verificación Bit-Perfect.
- **Explorador de Música Integrado en Terminal (`[o]` / `[Tab]`)**:
  - Arranque directo sin argumentos CLI (incluso con doble clic en Windows), navegación por unidades y carpetas, accesos rápidos `[1..5]`, filtro en vivo `[/]`, ruta directa pegable `[g]`, reproducción de álbum completo `[p]` y encolado Gapless en vivo `[e]`.

---

## Arquitectura del Workspace

```text
TERMINAL HIFI/
├── Cargo.toml                       # Workspace (Rust 1.94, Edition 2024, perfiles dev/release optimizados)
├── crates/
│   ├── audio-core/                  # Motor de audio Hi-Fi desacoplado de la interfaz
│   │   ├── build.rs                 # Compilación nativa C++17 (`thfi_dsp`) con respaldo Rust para cross-check
│   │   ├── cpp/                     # Núcleo DSP nativo en C++17 (`dsp.h`, `dsp.cpp`)
│   │   ├── src/
│   │   │   ├── backend/             # WASAPI exclusivo y compartido (Windows) + ALSA `hw:` (Linux)
│   │   │   ├── decoder/             # Symphonia (gapless), `.dsf` y `.dff` nativos (DoP + DSD→PCM) y `DualSourcePreloader`
│   │   │   ├── dsp.rs               # Enlace FFI seguro al DSP C++17 (ganancia 64-bit, TPDF, FIR DSD→PCM planar e intercalado)
│   │   │   ├── format.rs            # Bus canónico `i32` justificado a la izquierda (`S16`, `S24Packed`, `S24In32`, `S32`)
│   │   │   ├── metadata.rs          # Lectura de etiquetas (`lofty` 0.26, `DIIN`+`ID3v2`), `REPLAYGAIN_*` y portadas
│   │   │   ├── meter.rs             # Acumulador lock-free de vúmetro estéreo RMS / Peak en dBFS
│   │   │   ├── player.rs            # Orquestación de hilos `thfi-decode` / `thfi-render` y control en caliente
│   │   │   ├── replaygain.rs        # ReplayGain 2.0 (EBU R128 + True Peak 4×), cancelable y con progreso
│   │   │   ├── resampler.rs         # Remuestreador 64-bit `rubato::Fft<f64>` (`BlackmanHarris2`)
│   │   │   ├── signal_path.rs       # Auditoría de ruta de señal en 4 etapas (estilo Roon)
│   │   │   └── spectrum.rs          # Tap RT lock-free + analizador FFT logarítmico de 64 bandas (20 Hz–20 kHz)
│   │   ├── examples/play.rs         # Reproductor CLI ligero con controles interactivos y `--features rt-alloc-check`
│   │   └── tests/                   # Pruebas de integración (`decode_wav`, `decode_dsf`, `decode_dff`, `gapless`)
│   └── player-tui/                  # Binario `terminal-hifi` (`ratatui` 0.30 + `crossterm` 0.29 + `image` 0.25)
│       └── src/
│           ├── lib.rs               # Estado, explorador y portadas compartidos
│           ├── main.rs              # Terminal (Windows y Linux)
│           └── bin/                 # terminal-hifi-gui.rs y desktop/ (Windows, Win32 + GDI)
└── README.md
```

---

## Reglas Estrictas de Tiempo Real

El bucle WASAPI de salida (`thfi-render`) está diseñado con estas reglas.

1. **Cero asignaciones en el heap** dentro del bucle en tiempo real (auditable en ejecución mediante `--features rt-alloc-check` con `assert_no_alloc`).
2. **Cero `Mutex`, `RwLock`, `log::*` o E/S de disco** dentro del bucle RT.
3. **Comunicación exclusivamente lock-free** mediante ring buffers SPSC (`rtrb`) para audio (`i32` canónico justificado a la izquierda), vúmetro (`MeterFrame`) y tap mono de espectro FFT.
4. **Salida en Windows**. La terminal conserva el modo exclusivo. WinUI admite WASAPI compartido y acceso exclusivo. La ruta compartida siempre se identifica como no Bit-Perfect.
5. **Planificación multimedia resistente a Ahorro de Energía**: `thfi-render` corre en MMCSS `"Pro Audio"` y `thfi-decode` en MMCSS `"Audio"` con `ThreadPowerThrottling` (`EcoQoS`) desactivado en Windows 10/11.

---

## Resumen de Versiones

| Versión | Fecha | Enfoque principal |
| --- | --- | --- |
| **`v0.18.0`** | 2027-01-01 | Nuevo escritorio, actividad por día y salida automática en Windows |
| **`v0.17.1`** | 2027-01-01 | Paleta por portada, transparencias y vista ampliada adaptable |
| **`v0.17.0`** | 2026-12-31 | WinUI 3, biblioteca por género, estadísticas locales, app-core, DLL y salida ASIO x64 |
| **`v0.16.0`** | 2026-12-31 | Biblioteca, CUE y letras, sesión, EQ paramétrico, FIR, códecs externos, IPC y controles multimedia |
| **`v0.9.0`** | 2026-12-31 | Ecualizador de 15 bandas en Windows y terminal, limitador y publicación de ejecutables |
| **`v0.8.0`** | 2026-12-31 | Ventana nativa de Windows, ALSA en Linux, silencio DoP, continuidad de la cola y fin del remuestreo |
| **`v0.7.0`** | 2026-12-31 | Portada fija siempre en **Color HD 24-bit** con marco blanco (se elimina `[c]` y modos ASCII), **espectro FFT simétrico de 64 bandas** (`20 Hz ↔ 20 kHz`) y **Cola desplazable/navegable** (`↑`/`↓`, `PgUp`/`PgDn`, `Enter`) |
| **`v0.6.0`** | 2026-12-30 | Soporte nativo optimizado para **`.dff` (Philips DSDIFF)** con decimación intercalada directa en C++17 (DSD64–DSD512), lectura de 512 KB, fusión multi-etiqueta (`DIIN` + `ID3v2`) y gradiente suave continuo en vúmetros y espectro FFT |
| **`v0.5.0`** | 2026-12-30 | Arranque sin argumentos CLI y **Explorador de Música** integrado en terminal (`[o]`/`[Tab]`): navegación por unidades/carpetas, accesos rápidos `[1..5]`, filtro en vivo `[/]`, ruta directa `[g]`, reproducción de álbum `[p]` y encolado Gapless `[e]` |
| **`v0.4.0`** | 2026-12-30 | Portadas de álbum en terminal en **Color HD 24-bit** (`▀`/`▌` + `Lanczos3`), modos **ASCII Color / Clásico** (`[c]`), extracción embebida (`lofty`) + respaldo de carpeta y carga asíncrona (`thfi-cover`) |
| **`v0.3.0`** | 2026-12-30 | Optimización extrema de `.dsf` (DSD64–DSD512), decimador FIR C++17 reescrito, negociación directa sin remuestreo, `rubato::Fft<f64>`, inmunidad a Ahorro de Energía (`EcoQoS`) y optimización de TUI/perfiles |
| **`v0.2.1`** | 2026-12-29 | Análisis ReplayGain EBU R128 asíncrono en segundo plano (`thfi-rg`) con progreso en vivo, cancelación limpia y medición PCM para archivos `.dsf` |
| **`v0.2.0`** | 2026-12-29 | Núcleo DSP nativo C++17, `.dsf` completo (DoP v1.1 + FIR Kaiser), True Gapless (`DualSourcePreloader`), WASAPI `Events`/`Polling`, volumen físico DAC, ReplayGain 2.0, Signal Path, FFT 64 bandas y TUI completa (`terminal-hifi`) |
| **`v0.1.0`** | 2026-12-29 | Hito 1.1: fundación del Cargo Workspace, traits `AudioBackend`/`Decoder`, bus `i32` lock-free, WASAPI Exclusivo inicial, stub ALSA `hw:`, `symphonia` y vúmetro RMS/Peak |

---

## Historial Detallado de Versiones y Cambios (Changelog)

### 0.8.0 · Reproducción y escritorio

- El volumen y el silencio se aplican antes del primer bloque al cambiar de pista o reabrir la salida.
- La salida PCM silenciada entrega ceros. DoP mantiene los marcadores alternados incluso en pausa.
- El remuestreador descarta el retardo inicial del filtro y vacía su cola hasta alcanzar la duración calculada. La prueba incluye un impulso en la última muestra.
- La cola se entrega antes de decodificar. El título y el contador siguen los frames enviados al dispositivo, incluso al cruzar varias pistas breves en una actualización. El dispositivo puede añadir su propia latencia.
- La interfaz nativa y la terminal comparten `App`. La salida de Linux utiliza la biblioteca ALSA del sistema.

### `v0.7.0` — 2026-12-31 · Portada HD Permanente con Marco Blanco, FFT Simétrico y Cola Navegable

- **Portada fija en Color HD 24-bit y marco blanco** (`crates/player-tui/src/cover.rs`, `src/ui.rs`, `src/app.rs`, `src/main.rs`):
  - La portada de álbum queda fijada permanentemente en renderizado sub-píxel **Color HD 24-bit** (`▀` / `▌` adaptativo + `Lanczos3`), eliminando `CoverMode`, los modos ASCII y la tecla `[c]` (se conserva `Ctrl+C` para salir).
  - El recuadro del panel de portada cambia de morado (`Color::Magenta`) a **blanco (`Color::White`)** con título `" Portada HD "`.
- **Espectro FFT de 64 bandas completamente simétrico** (`crates/player-tui/src/ui.rs`):
  - Nuevo remapeador `sample_symmetric_spectrum` en espejo horizontal (`20 kHz ◄ 20 Hz ► 20 kHz`) con eje central en los graves y distribución fraccional uniforme de las 64 bandas hacia ambos extremos, garantizando simetría exacta en cualquier ancho de terminal par o impar y relación 1:1 en anchos de 128 columnas.
- **Cola de reproducción (`Cola`) navegable de arriba a abajo** (`crates/player-tui/src/app.rs`, `src/main.rs`, `src/ui.rs`):
  - Desplazamiento vertical fluido por toda la cola mediante `↑`/`↓` (o `k`/`j`), `PgUp`/`PgDn`, `Home`/`End` y reproducción inmediata de la pista seleccionada con `Enter`, manteniendo `+`/`=` y `-` dedicados al volumen.
  - Renderizado con estado persistente (`ListState`), barra de resaltado, indicador `▸` de cursor independiente de la pista en reproducción (`▶`) y seguimiento automático durante transiciones True Gapless cuando el cursor acompaña a la pista activa.
- **Documentación completa** (`README.md`):
  - Se incorporó la sección **"Todas las Funciones del Reproductor"**, el árbol de módulos actualizado y los nuevos atajos de teclado.

### `v0.6.0` — 2026-12-30 · Soporte Nativo `.dff` (Philips DSDIFF) Optimizado y Gradientes Suaves en TUI

- **Decodificador nativo Philips DSDIFF (`.dff`) de alto rendimiento** (`crates/audio-core/src/decoder/dff.rs`, `cpp/dsp.cpp`, `dsp.rs`, `decoder/mod.rs`, `player.rs`, `metadata.rs`, `signal_path.rs`, `tests/decode_dff.rs`):
  - Analizador big-endian completo (`FRM8`/`DSD ` + `PROP`/`SND ` `FS  `/`CHNL`/`CMPR` + `DSD `) con lectura acotada que ignora chunks finales (`DIIN`, `COMT`, `ID3 `) y rechazo claro para `.dff` comprimidos con DST.
  - Nueva ruta directa **`thfi_dsd_decimator_process_interleaved`** en C++17 que desintercala y decima clusters `[L0, R0, ...]` sin copia planar intermedia en Rust, lotes adaptativos de hasta 64–128 KB (`32,768` clusters por lectura en DSD128) y `BufReader` de **512 KB**.
  - Reproducción **DoP v1.1** (`0x05`/`0xFA`, nativo MSB-first sin inversión de bits) y fallback automático **DSD → PCM** con negociación directa a la frecuencia nativa del DAC sin remuestreo, `seek` alineado, análisis EBU R128 (`[a]`), fusión de metadatos `DIIN` (`DIAR`/`DITI`) + `ID3v2`, Signal Path (`DFF DoP v1.1` / `DFF → PCM`) y soporte en el Explorador de Música (`[DFF · XX.X MB]`).
- **Gradiente visual suave y uniforme** (`crates/player-tui/src/ui.rs`):
  - Sustitución de las franjas rígidas de colores primarios en el espectro FFT y los vúmetros estéreo por un gradiente continuo 24-bit RGB de baja saturación (`hifi_soft_gradient`) con transiciones suaves (`smoothstep`) entre verde-azulado pizarra, salvia, ámbar champán y coral cálido atenuado.

### `v0.5.0` — 2026-12-30 · Arranque Directo sin Argumentos y Explorador de Música Integrado

- **Apertura directa sin rutas CLI** (`crates/player-tui/src/main.rs`, `src/app.rs`):
  - Ahora puedes abrir `terminal-hifi.exe` (incluso con doble clic en Windows) o ejecutar `cargo run --release -p player-tui` sin pasar archivos ni carpetas; la interfaz se inicia automáticamente en el **Explorador de Música**.
- **Explorador interactivo de archivos, carpetas y unidades** (`crates/player-tui/src/browser.rs`, `src/ui.rs`):
  - Accesible en cualquier momento durante la reproducción pulsando **`[o]`** o **`[Tab]`** sin interrumpir la música que ya está sonando.
  - Navegación fluida con lista desplazable (`↑/↓`, `PgUp/PgDn`, `Enter`/`→` para entrar, `←`/`Backspace` para subir hasta la lista de unidades `C:\`, `D:\`... en Windows).
  - Muestra carpetas y solo archivos de audio soportados con insignia de formato y tamaño (`[DSF · 214.2 MB]`, `[FLAC · 34.5 MB]`).
  - **Accesos rápidos**: `[1]` Música · `[2]` Escritorio · `[3]` Descargas · `[4]` Carpeta actual · `[5]` Unidades del sistema.
  - **Filtro en vivo `[/]`** y **ruta directa `[g]`** (admite escribir o pegar rutas de Windows, limpiando automáticamente comillas de *"Copiar como ruta de acceso"*).
  - **Reproducción de archivo `[Enter]`**, **reproducción de álbum/carpeta completa `[p]` / `[Espacio]`** y **encolado Gapless en vivo `[e]`** (precarga automáticamente la siguiente pista si la cola estaba en el último tema).

### `v0.4.0` — 2026-12-30 · Portadas de Álbum en Terminal (Color HD 24-bit + ASCII Art)

- **Extracción de portadas en `audio-core`** (`src/metadata.rs`, `src/lib.rs`):
  - Nueva función `read_cover_art(path)` que lee imágenes embebidas mediante `lofty` (FLAC `PICTURE`, ID3v2 `APIC` en MP3/WAV/AIFF/`.dsf`, MP4 `covr`, Vorbis; priorizando `CoverFront`) y, como respaldo, detecta automáticamente imágenes en la carpeta del álbum (`cover.*`, `folder.*`, `front.*`, `album.*`, `artwork.*`, `portada.*`).
- **Motor de renderizado de portadas sin bloqueo en `player-tui`** (`src/cover.rs`, `src/app.rs`, `src/ui.rs`, `src/main.rs`):
  - Carga y decodificación de imágenes (`JPEG`, `PNG`, `WebP`, `BMP` con `image` 0.25) en un hilo de fondo (`thfi-cover`) con miniatura cacheada (`256×256`) y caché por `(ancho, alto, modo)` para consumo 0 % de CPU a 60 FPS.
  - **3 modos ciclables en caliente con `[c]`**:
    1. **`Color HD`** (predeterminado): renderizado sub-píxel TrueColor de 24 bits mediante bloques universales CP437 (`▀` horizontal + `▌` vertical adaptativo por borde) con remuestreo `Lanczos3`.
    2. **`ASCII Color`**: arte ASCII de 10 niveles de luminancia perceptual Rec.709 coloreado en 24 bits RGB.
    3. **`ASCII Clásico`**: arte ASCII monocromo de alto contraste para cualquier terminal.
  - **Respaldo estilizado**: disco Hi-Fi/SACD centrado con la insignia del códec activo cuando la pista carece de portada.

### `v0.3.0` — 2026-12-30 · Optimización `.dsf` (DSD64–DSD512), Remuestreo FFT e Inmunidad a Ahorro de Energía

#### Decimador FIR C++17 y decodificación `.dsf`
- **Soporte completo DSD64, DSD128, DSD256 y DSD512** (`crates/audio-core/cpp/dsp.h`, `cpp/dsp.cpp`, `src/dsp.rs`, `src/decoder/dsd.rs`): factores de decimación ampliados a `16x`, `32x`, `64x`, `128x`, `256x` y `512x` con longitud FIR adaptativa de fase lineal Kaiser (`beta = 8.6`, de 512 a 2048 taps).
- **Eliminación total de `reverse_bits()` en DSD→PCM**: el parámetro `lsb_first` se integra directamente al construir la tabla LUT en `thfi_dsd_decimator_new`, evitando invertir millones de bytes por segundo en tiempo real.
- **Reescritura de `thfi_dsd_decimator_process` para caché L1/L2 y alto IPC**:
  - Tabla LUT en `float32` (64 KB para 512 taps frente a 128 KB en `double`, reduciendo a la mitad la presión de caché).
  - Eliminación de todas las llamadas por muestra a `std::memmove` / `std::memcpy` mediante una ventana deslizante contigua por bloque por canal (`staging`).
  - Acumulación desenrollada de 4 vías (`acc0..acc3`) para romper dependencias de latencia en coma flotante.
  - Eliminación de las llamadas externas a `ucrtbase!llround` en MSVC mediante redondeo inline rápido en `quantize_tpdf_left_justified`.
- **Lectura `.dsf` más rápida y eficiente** (`src/decoder/dsd.rs`): `BufReader` ampliado de 8 KB a **256 KB** y tabla `BIT_REVERSE_TABLE` evaluada en tiempo de compilación para empaquetado DoP.

#### Negociación directa al DAC y remuestreador síncrono 64-bit
- **Decimación directa DSD → frecuencia nativa del DAC sin remuestreo** (`src/player.rs`, `src/backend/wasapi.rs`): si el DAC rechaza DoP y 88.2 kHz pero acepta `44.1 kHz` o `176.4 kHz` en exclusivo (ej. Realtek HDA), el filtro FIR C++ decima directamente a la frecuencia negociada con **cero remuestreo intermedio**.
- **Fallback inteligente de tasas WASAPI**: para fuentes `≤ 96 kHz`, al cruzar de familia de reloj prioriza `96 kHz` / `48 kHz` en lugar de escalar innecesariamente a `192 kHz`.
- **Caché de rechazo DoP y lectura única de metadatos**: `Player` recuerda `(dispositivo, tasa DSD)` cuando un DAC no soporta DoP para evitar reintentos fallidos en álbumes `.dsf`, y lee metadatos una sola vez por pista.
- **Remuestreador síncrono `rubato::Fft<f64>`** (`src/resampler.rs`): sustituye el motor `Async<f64>` cúbico de 256 taps por el motor síncrono **`Fft<f64>` (`BlackmanHarris2`)** para todas las frecuencias estándar (30×–50× más rápido y fase lineal exacta) con drenado por cursor sin desplazamientos repetidos en `Vec`.

#### Inmunidad al Modo Ahorro de Energía de Windows (`EcoQoS`) y optimización de TUI
- **QoS multimedia en `thfi-decode`** (`src/backend/wasapi.rs`, `src/backend/mod.rs`, `src/player.rs`): desactivación explícita de `ThreadPowerThrottling` (`SetThreadInformation` con `PROCESS_POWER_THROTTLING_EXECUTION_SPEED`) y registro en MMCSS **`"Audio"`** (por debajo de `"Pro Audio"` de `thfi-render`) para impedir que Windows estrangule la decodificación en modo Ahorro de Energía.
- **Buffer holgado y arranque sin *underruns*** (`src/player.rs`): ring buffer SPSC dimensionado a `≥ 1 s` incluso a 192 kHz, colchón de `200 ms` en modo DSP y sincronización de inicio mediante bandera atómica `prefill_ready` antes de soltar la pausa de arranque.
- **TUI sin asignaciones redundantes y perfiles optimizados** (`Cargo.toml`, `build.rs`, `src/spectrum.rs`, `crates/player-tui/src/ui.rs`, `main.rs`):
  - `[profile.dev]` configurado con `opt-level = 2` (y dependencias en `opt-level = 3`), `opt-level = 3` en `build.rs` y `[profile.release]` con `opt-level = 3` + Thin LTO.
  - `SpectrumAnalyzer::drain_and_compute` omite FFTs redundantes en pausa o entre periodos WASAPI sin inyectar ceros falsos.
  - `draw_spectrum` usa `&'static str` en lugar de `ch.to_string()`, eliminando ~96,000 asignaciones en heap/s, y `run_tui_loop` drena todos los eventos de teclado pendientes con ritmo de cuadro estable (`Instant`).

---

### `v0.2.1` — 2026-12-29 · Análisis EBU R128 Asíncrono No Bloqueante y Corrección DSD

- **Corrección del congelamiento de la TUI al pulsar `a`** (`src/replaygain.rs`, `crates/player-tui/src/app.rs`, `src/ui.rs`):
  - Nueva API `analyze_track_replaygain_cancellable(path, cancel, progress_pct)` con cancelación atómica inmediata (`AtomicBool`) y porcentaje de avance (`AtomicU8`, `0..=100`).
  - La tecla `a` ahora ejecuta el análisis en un hilo dedicado en segundo plano (`thfi-rg`), manteniendo la TUI, el vúmetro, el espectro FFT y todos los controles interactivos respondiendo a **60 FPS**.
  - Indicador de avance en vivo (`[⟳ EBU R128 XX%]`) en el pie de estado y junto a `RG:` en la barra de transporte.
  - Caché en memoria de los valores ReplayGain analizados por pista durante toda la sesión (se conservan al cambiar de pista o alternar `Events`/`Polling`) y cancelación limpia al pulsar `q`/`Esc`.
- **Medición EBU R128 correcta para `.dsf`**: `analyze_source_state_cancellable` abre los `.dsf` siempre en modo `DsdOutputMode::Pcm` (88.2 kHz FIR C++) para medir la señal de audio real en lugar de marcadores DoP `0x05`/`0xFA`.

---

### `v0.2.0` — 2026-12-29 · Suite Audiófila Completa (C++17 DSP, DSD Nativo, True Gapless y TUI)

- **Núcleo DSP nativo en C++17 (`thfi_dsp`)** (`build.rs`, `cpp/dsp.h`, `cpp/dsp.cpp`, `src/dsp.rs`):
  - Procesamiento de ganancia en `f64`, protección anti-clipping y **dithering TPDF** a 16/24/32 bits.
  - Decimador FIR paso bajo fase lineal de 512 taps (ventana Kaiser) para DSD64/DSD128 → PCM de 24 bits con respaldo equivalente en Rust para compilación cruzada.
- **Decodificador `.dsf` nativo y formatos ampliados** (`src/decoder/dsd.rs`, `src/decoder/symphonia_dec.rs`):
  - Empaquetado **DoP v1.1** (`0x05`/`0xFA`) sobre 24 bits sin caer jamás a 16 bits, más fallback automático a DSD→PCM cuando el DAC rechaza DoP.
  - `symphonia` 0.6 con `gapless = true`, recuperación ante `ResetRequired`, `seek` preciso por `TimeBase` y soporte para FLAC, WAV, AIFF, MP3, Ogg Vorbis, ALAC y AAC/M4A.
- **True Gapless y precarga dual** (`src/decoder/preloader.rs`, `src/player.rs`):
  - Precarga en segundo plano (`DualSourcePreloader`, hilo `thfi-preload`) para transiciones **True Gapless (0 ms de corte)** reutilizando el stream WASAPI Exclusivo cuando coincide el formato, reapertura limpia al cambiar la frecuencia y micro-crossfade cosenoidal de 35 ms opcional en modo DSP para contenedores no gapless.
- **WASAPI Exclusivo Dual + Volumen por Hardware DAC** (`src/backend/wasapi.rs`):
  - Soporte para **`EventsExclusive`** y **`PollingExclusive`** (con sonda de avance DMA de 35 ms, fallback automático a `EventsExclusive` y margen de guarda cíclico `poll_guard` para evitar bloqueos de `GetCurrentPadding` en drivers WaveRT / Realtek HDA).
  - Control de volumen físico del DAC mediante `IAudioEndpointVolume` (`HardwareEndpoint`) en modo Bit-Perfect, selección de dispositivo por `device_id` o subcadena, vaciado lock-free `flush_ring` al hacer `seek` y detección `device_lost`.
- **ReplayGain 2.0, Metadatos, Signal Path y Espectro FFT** (`src/replaygain.rs`, `src/metadata.rs`, `src/signal_path.rs`, `src/spectrum.rs`):
  - Normalización EBU R128 (`-18.0 LUFS`, True Peak 4×, modos `Off`/`Pista`/`Álbum`, preamplificador `[-15, +15] dB`) con bypass total en Bit-Perfect.
  - Lectura de metadatos (`title`, `artist`, `album`, `year`, `genre`, `track`, `bitrate`, `REPLAYGAIN_*`) con `lofty` 0.26.
  - Inspector **Signal Path** en 4 etapas con verificación Bit-Perfect y analizador **FFT logarítmico de 64 bandas** (ventana de Hann de 2048 muestras) alimentado por un tap SPSC lock-free desde `thfi-render`.
- **Interfaz TUI completa (`crates/player-tui` → `terminal-hifi`) y CLI mejorada** (`examples/play.rs`):
  - Pantalla completa en terminal con metadatos, pausa/reanudación con `[Espacio]`, barra de transporte, vúmetro estéreo L/R con *Peak Hold*, espectro FFT de 64 bandas, Signal Path, cola Gapless y controles completos en tiempo real.

---

### `v0.1.0` — 2026-12-29 · Hito 1.1: Fundación del Motor Bit-Perfect

- Creación del Cargo Workspace dividido en `crates/audio-core` y `crates/player-tui`.
- Definición de los traits desacoplados `AudioBackend`, `OutputStream` y `Decoder`.
- Bus interno canónico `i32` justificado a la izquierda con empaquetado exacto a `S16`, `S24Packed`, `S24In32` y `S32`.
- Separación estricta `thfi-decode` / `thfi-render` mediante ring buffers lock-free (`rtrb`), cero asignaciones en el hilo RT (`--features rt-alloc-check`) y canal lock-free de vúmetro estéreo RMS/Peak en dBFS (`MeterFrame`).
- Implementación inicial de **WASAPI Modo Exclusivo** en Windows con MMCSS `"Pro Audio"` y cambio de frecuencia de muestreo por archivo, preparación del backend **ALSA `hw:`** en Linux, decodificación base con `symphonia` (FLAC, WAV, MP3), estructura inicial de `.dsf` y ejemplo de reproducción en consola (`examples/play.rs`).

---

## Compilación y Uso

### Requisitos

- **Rust `1.94+`** (Edition 2024)
- **Windows**: Visual Studio Build Tools (`cl.exe` con soporte C++17) para compilar el módulo nativo `thfi_dsp`
- **Linux**: `g++` o `clang++` con soporte C++17 más pkg-config y los archivos de desarrollo de ALSA

### Ejecutar la TUI (`terminal-hifi`)

```powershell
# Abrir directamente sin argumentos (abre el Explorador de Música en terminal)
cargo run --release -p player-tui

# Compilar binario optimizado de producción (se puede abrir con doble clic)
cargo build --release -p player-tui

# Listar dispositivos WASAPI/ALSA y sus IDs
cargo run --release -p player-tui -- --list-devices

# Reproducir archivos o una carpeta completa (FLAC, WAV, MP3, ALAC, AAC, DSF, DFF...)
cargo run --release -p player-tui -- "ruta\a\mi_album\"
cargo run --release -p player-tui -- cancion1.flac cancion2.flac tema.dsf tema.dff

# Seleccionar un DAC específico y usar PollingExclusive
cargo run --release -p player-tui -- --device "DAC" --polling "ruta\a\mi_album\"

# Iniciar en modo DSP 64-bit C++ con ReplayGain 2.0 por álbum
cargo run --release -p player-tui -- --dsp --replaygain album "ruta\a\mi_album\"

# Forzar decimación FIR C++ DSD→PCM en lugar de probar DoP primero
cargo run --release -p player-tui -- --dsd-pcm tema.dff
```

### Opciones CLI disponibles (`terminal-hifi`)

| Opción | Descripción |
| --- | --- |
| `--list-devices` | Lista los dispositivos de salida disponibles y sus `device_id` |
| `--device <id-o-nombre>` | Selecciona el DAC por `device_id` exacto o subcadena del nombre |
| `--polling` | Usa `PollingExclusive` en lugar de `EventsExclusive` |
| `--dsp` | Inicia en modo DSP 64-bit C++ (ReplayGain, volumen TPDF, remuestreo) |
| `--fallback-resample` | Permite remuestreo FFT en exclusivo si el DAC rechaza la frecuencia original |
| `--replaygain <off\|track\|album>` | Configura ReplayGain 2.0 (desactiva bypass Bit-Perfect si no es `off`) |
| `--preamp <dB>` | Preamplificador ReplayGain en `[-15.0, +15.0] dB` en pasos de `0.5 dB` |
| `--dsd-pcm` | Fuerza decimación FIR C++ DSD→PCM para archivos `.dsf` y `.dff` |

### Atajos de teclado en la TUI

| Tecla | Acción |
| --- | --- |
| `Espacio` | Pausa / Reanudar (retiene el flujo exclusivo) |
| `o` / `Tab` | Abrir / Cerrar el **Explorador de Música** (elegir archivo, carpeta o encolar) |
| `↑` / `↓` (o `k` / `j`) | Mover el cursor arriba / abajo en la **Cola** |
| `PgUp` / `PgDn` / `Home` / `End` | Desplazamiento rápido por la **Cola** |
| `Enter` | Reproducir la pista seleccionada en la **Cola** |
| `←` / `→` | Retroceder / Avanzar 5 s (`Seek`) |
| `n` / `p` | Siguiente / Anterior pista (o reiniciar pista si lleva > 3 s) |
| `+` (`=`) / `-` | Volumen (Hardware DAC en Bit-Perfect, o 64-bit TPDF en modo DSP) |
| `m` | Silenciar o restaurar la salida PCM o DoP |
| `b` | Alternar **Bit-Perfect** ↔ **DSP 64-bit C++** conservando la posición |
| `r` | Ciclar **ReplayGain 2.0** (`Off` → `Pista` → `Álbum`) |
| `t` | Alternar temporización WASAPI (`Events` ↔ `Polling`) |
| `a` | Analizar sonoridad **EBU R128** en segundo plano (sin bloquear la interfaz) |
| `q` / `Esc` / `Ctrl+C` | Cancelar tareas activas, detener audio limpiamente y salir |

### Utilidad CLI rápida (`examples/play`)

```powershell
# Reproducción directa en consola
cargo run --release -p audio-core --example play -- ruta\cancion1.flac ruta\cancion2.flac

# Auditoría estricta de cero asignaciones en el hilo de tiempo real (perfil dev optimizado)
cargo run -p audio-core --features rt-alloc-check --example play -- ruta\cancion.flac
```

---

## Pruebas y Verificación de Calidad

```powershell
# Suite completa de pruebas unitarias y de integración
cargo test --workspace --locked

# Análisis estático estricto (incluyendo auditoría RT `rt-alloc-check`)
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features audio-core/rt-alloc-check -- -D warnings

# Verificación cruzada para Linux
cargo check --workspace --target x86_64-unknown-linux-gnu
```

## Comprobación antes de distribuir

1. Reproduce un WAV corto seguido de otro del mismo formato. El título debe cambiar al consumir la última muestra de la primera pista.
2. En DSP selecciona 25 % de volumen, activa el silencio y cambia de pista. Verifica ambos controles antes de restaurar el sonido.
3. Prueba pistas de 44.1 y 48 kHz con una salida compatible. Comprueba la frecuencia en el panel del DAC y el avance de la cola.
4. En Windows abre la ventana, selecciona varios archivos, agrega una carpeta arrastrándola y prueba los controles. Comprueba también la terminal y el cambio de temporización con T.
5. Con hardware compatible con DoP, comprueba con volumen físico bajo el silencio, la pausa y la reanudación. Repite con conversión a PCM.
