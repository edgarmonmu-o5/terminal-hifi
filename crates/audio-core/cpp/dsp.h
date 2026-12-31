#ifndef TERMINAL_HIFI_DSP_H
#define TERMINAL_HIFI_DSP_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/// Aplica ganancia lineal en 64 bits (`double`), protección opcional contra clipping
/// y dithering TPDF a `target_valid_bits` (16, 24 o 32), escribiendo muestras PCM
/// canónicas `int32_t` justificadas a la izquierda.
void thfi_dsp_f64_to_i32_tpdf(
    const double* in_f64,
    int32_t* out_i32,
    size_t count,
    double linear_gain,
    int prevent_clipping,
    uint16_t target_valid_bits,
    uint64_t* rng_state
);

/// Variante directa desde muestras canónicas `int32_t` justificadas a la izquierda
/// hacia `int32_t` con procesamiento en 64 bits y dithering TPDF.
void thfi_dsp_i32_gain_tpdf(
    const int32_t* in_i32,
    int32_t* out_i32,
    size_t count,
    double linear_gain,
    int prevent_clipping,
    uint16_t target_valid_bits,
    uint64_t* rng_state
);

/// Estado opaco del decimador FIR paso bajo de fase lineal (ventana Kaiser, 512..2048 taps)
/// para conversión DSD64/DSD128/DSD256/DSD512 -> PCM de 24 bits en `int32_t`.
typedef struct ThfiDsdDecimator ThfiDsdDecimator;

/// Crea un decimador FIR para `dsd_rate` (DSD64..DSD512), `pcm_rate` (factor 16x..512x),
/// `channels` (1..=8) y orden de bits de entrada (`lsb_first != 0` para `.dsf` estándar
/// `bits_per_sample == 1`, `0` para MSB-first). Devuelve NULL si los parámetros no son válidos.
ThfiDsdDecimator* thfi_dsd_decimator_new(
    uint32_t dsd_rate,
    uint32_t pcm_rate,
    uint32_t channels,
    int lsb_first
);

/// Reinicia las líneas de retardo del filtro a silencio DSD (media DC cero).
void thfi_dsd_decimator_reset(ThfiDsdDecimator* dec);

/// Libera el decimador creado con `thfi_dsd_decimator_new`.
void thfi_dsd_decimator_free(ThfiDsdDecimator* dec);

/// Procesa bloques planares por canal (`channels` bloques de paso `stride_bytes_per_ch`,
/// usando `valid_bytes_per_ch` bytes útiles por canal) en el orden de bits configurado
/// (`lsb_first`) y escribe muestras PCM intercaladas `int32_t` justificadas a la izquierda
/// (24 bits + TPDF) en `out_i32`.
///
/// Devuelve el número de **frames** PCM escritos.
size_t thfi_dsd_decimator_process(
    ThfiDsdDecimator* dec,
    const uint8_t* planar_bytes,
    size_t stride_bytes_per_ch,
    size_t valid_bytes_per_ch,
    int32_t* out_i32,
    size_t max_out_frames
);

/// Procesa clusters byte-intercalados (`[L0, R0, L1, R1, ...]`, formato nativo Philips `.dff`)
/// directamente sin copia planar intermedia en Rust y escribe muestras PCM intercaladas `int32_t`.
size_t thfi_dsd_decimator_process_interleaved(
    ThfiDsdDecimator* dec,
    const uint8_t* interleaved_bytes,
    size_t valid_clusters,
    int32_t* out_i32,
    size_t max_out_frames
);

#ifdef __cplusplus
}
#endif

#endif // TERMINAL_HIFI_DSP_H
