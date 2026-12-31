## Terminal Hi-Fi 0.9.0

El nuevo ecualizador de 15 bandas permite ajustar graves, medios y agudos entre −12 y +12 dB. La ventana de Windows y la terminal utilizan el mismo motor de audio de 64 bits.

### Windows 10 y 11 de 64 bits

1. Descarga **Terminal_HiFi_0.9.0_Windows_x64.zip** y extrae su contenido.
2. Abre **terminal-hifi-gui.exe** para usar la ventana o **terminal-hifi.exe** para usar la terminal.
3. Abre una canción y pulsa **E**. Arrastra una banda o usa las flechas izquierda y derecha para elegirla y arriba y abajo para ajustarla.

### Controles

- **X** activa o desactiva el ecualizador sin perder la curva. **0** devuelve todas las bandas a cero. **E** o **Esc** cierra el panel.
- **Espacio** pausa o reanuda, **M** silencia y **N** o **P** cambia de pista.
- El primer ajuste activa DSP. La curva se conserva durante la sesión. El modo Bit-Perfect omite el ecualizador. Antes de volver a ese modo con **B**, baja el volumen del amplificador porque se retira la atenuación digital.

Se aplican transiciones suaves y un limitador de picos de muestra enlazado entre canales. Las bandas que exceden la capacidad de la frecuencia de salida se omiten. Para compilar en Linux con ALSA, consulta el README del proyecto.
