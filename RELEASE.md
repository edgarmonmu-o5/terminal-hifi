# Terminal Hi-Fi 0.18.0 · Versión de prueba

## Novedades

- La ventana ahora reúne la navegación, la biblioteca y el reproductor en tres paneles. En ventanas pequeñas el menú se contrae y los controles pasan abajo.
- En **Salida → Automático** se sigue la salida que Windows tenga seleccionada. Al conectar audífonos Bluetooth revisa que Windows los use como salida. El volumen se sincroniza con el nivel general del dispositivo incluso sin una pista abierta. Cambiarlo afecta a las demás aplicaciones en esa salida. El silencio del reproductor sigue disponible.
- El botón **Bit-Perfect** solicita salida exclusiva. Si el dispositivo la rechaza, la ventana reintenta con PCM compartido y el indicador se actualiza. En exclusivo sin control físico, desactiva Bit-Perfect para recuperar el deslizador. Antes de activar un DAC exclusivo comprueba el nivel en el amplificador.
- Usa el clic derecho sobre una pista o un álbum para agregarlo al final de la cola o reproducirlo a continuación. Las opciones de edición de playlists también están en el menú contextual.
- **Inicio → Memoria musical** muestra tiempo, reproducciones, artistas y un calendario de 53 semanas. Los cuadros vacíos indican días sin escucha. Los tonos oscuros representan sesiones más largas.
- **Configuración → Apariencia → Oscuro** mantiene los tonos del álbum sobre un fondo más oscuro. Pulsa **Guardar preferencias**.

## Vista de álbum

- El reproductor, el fondo y el panel de biblioteca adoptan los colores de la portada. La pausa mantiene la paleta. Al detener la música o cuando falta la imagen, el tema predeterminado vuelve al azul marino con texto blanco.
- Si ya usabas el tema claro o el del sistema, selecciona **Configuración → Apariencia → Azul marino**. Conservas los ajustes de Mica, Acrylic y transparencia. El efecto del escritorio depende de que Windows permita transparencias.
- Pulsa la portada para ampliarla. Si la pista no tiene letra, la imagen queda centrada. Si tiene letra, usa el icono de letras para mostrarla u ocultarla.
- Pulsa **…** para acceder al espectro, al DSP y a la ruta de señal. La pequeña barra superior o **F12** cierran la vista. **F11** alterna la pantalla completa.

## Cómo empezar en Windows

1. Extrae el ZIP completo y conserva juntas las DLL. Abre **TerminalHiFi.exe** para usar la ventana o **terminal-hifi.exe** para usar la terminal.
2. En Inicio elige **+ Carpeta de música**. También puedes pulsar **F2**, escribir `:root D:\Música` con la ruta de tu carpeta y presionar Enter. Puedes registrar más carpetas del mismo modo. El análisis continúa en segundo plano. No mueve tus archivos.
3. Escribe parte del título, artista, álbum, género, carpeta o colección. Por ejemplo, «cancion» encuentra «Canción». Elige con las flechas y pulsa Enter. También puedes buscar año, formato, frecuencia o profundidad. Tras actualizar, deja terminar el primer escaneo para que aparezcan los géneros.
4. En F2 escribe `:help` para abrir el menú. Usa Esc para volver. Un resultado con **#12** identifica la pista 12 y **A3** identifica su álbum 3. Los números de abajo son ejemplos. Sustitúyelos por los de tu biblioteca.

## La ventana WinUI 3

- **Inicio** muestra días activos, racha, tiempo por día, artistas y álbumes más escuchados. El registro está disponible desde la versión 0.17.0 y se guarda localmente. Se cuentan los cuadros reproducidos, se excluyen pausas y saltos y se divide el tiempo al cruzar la medianoche.
- **Carpetas → una raíz → + Carpeta** crea un directorio real. **Colecciones → + Colección** crea una agrupación lógica. En Canciones, haz clic derecho en una pista y usa **Asignar álbum a colección** para asociar el álbum completo.
- Crea una lista en **Playlists → + Playlist**. En Canciones puedes añadir una pista o su álbum. Abre la lista para editar su orden. La cola permite arrastrar las filas.
- Haz clic en la portada o pulsa **F12** para ampliar la vista. **F11** alterna la pantalla completa. Win2D dibuja el espectro de izquierda a derecha, de graves a agudos. La vista de la terminal conserva su diseño.
- Abre **Configuración → Ayuda** para ver los atajos y el uso de los paneles.

## Biblioteca, listas y cola

| Objetivo | Comandos dentro de F2 |
| --- | --- |
| Ver carpetas y actualizar | `:folders`, `:roots`, `:scan`. Usa `:unroot 2` para retirar la segunda raíz del catálogo sin borrar música |
| Ver otros resultados | `:page 2 texto` muestra la segunda página de hasta 500 resultados. `:search texto` deja la consulta disponible para `:play-results` |
| Crear carpeta y colección | `:mkdir D:\Música\Conciertos` dentro de una raíz registrada y `:new-collection Directos` para agrupar sin mover archivos |
| Buscar por género | `:genres`, `:genre Jazz` o escribe el género junto a otros términos |
| Agrupar un álbum | `:album 3`, `:assign 3 Favoritos`, `:collections`, `:collection 1`, `:unassign 3 Favoritos` |
| Crear o editar una lista | `:new Viaje`, `:lists`, `:rename 1 Carretera`, `:show 1`, `:delete 1` |
| Agregar pista o álbum | `:add 1 12`, `:add-album 1 3` |
| Mover la cuarta pista al segundo lugar o retirar la segunda | `:move 1 4 2`, `:remove 1 2` |
| Importar o exportar M3U o M3U8 | `:import D:\Listas\Viaje.m3u8`, `:export 1 D:\Listas\Nueva.m3u`. Usa un destino nuevo y rutas locales |
| Reproducir | `:play-list 1`, `:play-album 3`, `:play-collection 1`, `:track 12` |
| Editar cola | `:queue`, `:enqueue 12`, `:play-next 12`, `:qmove 4 2`, `:qremove 3`. Si retiras la pista actual termina de sonar |
| Mezclar | `:shuffle track 42`, `:shuffle album 42`, `:shuffle off`. La semilla es opcional y reproduce el mismo orden para los mismos elementos pendientes |
| Repetir | `:repeat off`, `:repeat one` o `:repeat all`. Para repetir un álbum, reprodúcelo como cola |
| Consultar | `:history`, `:status`, `:lyrics` |

El escáner se ejecuta al inicio y cada minuto. Conserva las referencias a archivos ausentes y reconoce traslados cuando la huella de contenido coincide sin ambigüedad. Las hojas CUE usan INDEX 01 a 75 cuadros por segundo. Las pistas de la misma imagen pueden encadenarse sin reabrir la salida si el formato se mantiene. Otros reproductores pueden ignorar el comentario de extensión #THFI-CUE de listas exportadas y reproducir el archivo completo. Las letras tienen prioridad en un .lrc del mismo nombre, seguido del texto incrustado. Solo las letras con tiempos tienen línea activa.

## Sonido

**E** abre las 15 bandas de ±12 dB. Usa las flechas para cambiar la ganancia en pasos de 0.5 dB. Activar el procesamiento cambia a DSP. Bit-Perfect omite estos efectos. La ruta de señal indica si la salida realmente conserva los bits.

| Ajuste | Ejemplo en F2 |
| --- | --- |
| Ganancia previa y Q del ecualizador | `:preamp -5.5`, `:q 1.8` |
| Filtros paramétricos del 1 al 20 | `:peq 1 pk 1000 -2.5 1.4` usa número, tipo, Hz, dB y Q. Usa ls para graves y hs para agudos |
| Audífonos y balance | `:crossfeed 0.25` entre 0 y 1, `:balance -0.1` entre −1 y 1. Cero desactiva el efecto |
| Perfil y comparación | `:apo D:\EQ\Perfil.txt`, `:preset-save Casa`, `:presets`, `:preset Casa`, `:ab Casa` y luego `:ab` para alternar. El nivel se aproxima por respuesta en frecuencia |
| Restablecer | `:preset-delete Casa`, `:flat` |
| Convolución por FFT | `:fir D:\EQ\Impulso.wav` o `:fir off`. Usa la frecuencia de salida, un canal o tantos como la salida y hasta 65 536 muestras por canal |

El importador lee perfiles paramétricos AutoEq y Equalizer APO con Preamp y Filter ON de tipo PK, LS o HS. No interpreta scripts, Include ni GraphicEQ. El archivo FIR se configura por separado de los presets.

## Formatos y salidas

- Opus, WavPack PCM y DFF con DST requieren ffmpeg y ffprobe en PATH. Para WavPack DSD instala también wvunpack. Estos programas no vienen en el ZIP. DST y WavPack DSD se convierten a PCM. Para DSF y DFF sin compresión sigue disponible DoP con un DAC compatible.
- En Linux usa `terminal-hifi --device hw:0,0` para la salida directa. Para compartir el dispositivo usa `--dsp --device pipewire` o `--dsp --device pulse` con el complemento ALSA instalado. Estas salidas se marcan como compartidas y sin Bit-Perfect. Para DSD compartido añade `--dsd-pcm`.
- Para ASIO, instala el controlador x64 del fabricante del DAC. Elige **Audio y DSP → ASIO · nombre del controlador**. Desde la terminal consulta `--list-devices` y usa `--device "asio:Nombre"` con el ID exacto.
- Prueba primero un PCM y después un DSF o DFF sin compresión en modo Bit-Perfect. Pulsa el distintivo del reproductor y comprueba la ruta y la frecuencia en el DAC. La salida ASIO admite PCM entero de 16, 24, 24 en 32 y 32 bits en orden little-endian y DSD nativo en bytes LSB o MSB. Se rechaza una negociación incompatible. Para usar DoP selecciona WASAPI. Los efectos DSP requieren conversión a PCM.
- El controlador físico debe confirmar la frecuencia y el formato. Comprueba también pausa, búsqueda, cambio de pista y desconexión. Todavía falta validar este recorrido en hardware.

## Sesión y privacidad

La configuración se guarda en config.toml. La biblioteca, las listas y la sesión se guardan en library.sqlite3. Las portadas del sistema usan covers. Se guarda el avance cada cinco segundos y al salir normalmente. Abre sin argumentos para recuperar la última cola en pausa. La precisión depende del decodificador y de la salida.

| Sistema | Configuración | Datos |
| --- | --- | --- |
| Windows | %APPDATA%\TerminalHiFi | %LOCALAPPDATA%\TerminalHiFi |
| Linux | ~/.config/terminal-hifi | ~/.local/share/terminal-hifi |

Se respetan XDG_CONFIG_HOME y XDG_DATA_HOME. THFI_HOME sustituye ambos directorios para pruebas o uso portátil. Antes de actualizar, cierra el reproductor y copia esos directorios si ya tienes datos.

Con la app abierta, ejecuta en otra terminal `terminal-hifi --remote status`. También admite play, pause, stop, next, prev, queue y search seguido del texto. En PowerShell puedes usar `.\terminal-hifi.exe --remote pause`. El transporte es local mediante tubería de Windows o socket Unix. Los controles multimedia usan SMTC o MPRIS2 con una sesión de escritorio compatible.

La terminal detecta Kitty, iTerm2 y terminales que anuncian Sixel por variables de entorno. Usa THFI_GRAPHICS con auto, blocks, kitty, iterm2 o sixel. En caso de problemas elige blocks para usar los bloques de 24 bits.

Las integraciones externas empiezan apagadas. Para enviar escuchas habilita solo la opción elegida en config.toml y configura sus variables de entorno. Last.fm y ListenBrainz requieren curl. No guardes secretos en el repositorio.

| Opción | Variables | Información compartida |
| --- | --- | --- |
| lastfm | LASTFM_API_KEY, LASTFM_SECRET, LASTFM_SESSION | Artista, título y hora de escucha |
| listenbrainz | LISTENBRAINZ_TOKEN | Artista, título y hora de escucha |
| discord | DISCORD_CLIENT_ID | Artista y título mediante el cliente local de Discord |

## Alcance de la versión de prueba

Los ejecutables de Windows no llevan firma digital. Las pruebas automáticas usan señales sintéticas y salidas simuladas. Queda pendiente validar DAC físicos, controladores y accesibilidad de teclas y portadas en cada escritorio, así como cuentas externas reales. La versión estable anterior sigue disponible en https://github.com/edgarmonmu-o5/terminal-hifi/releases/tag/v0.9.0
