#include "dsp.h"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <vector>

namespace {

constexpr double kPi = 3.1415926535897932384626433832795;
constexpr double kI32FullScale = 2147483648.0;
constexpr double kInvI32FullScale = 1.0 / kI32FullScale;
constexpr double kSacdGain = 1.4142135623730951; // +3.0 dB sobre referencia SACD (50% modulación)
constexpr uint8_t kDsdSilenceMsb = 0x69;         // 0b01101001: 4 unos, 4 ceros (media DC exacta = 0)
constexpr uint8_t kDsdSilenceLsb = 0x96;         // bit-reversed 0x69 (media DC exacta = 0)
constexpr size_t kMinFirBytes = 64;              // 64 bytes = 512 taps mínimo
constexpr uint32_t kMaxChannels = 8;

inline uint64_t next_u64(uint64_t& state) {
    if (state == 0) {
        state = 0x9E3779B97F4A7C15ULL;
    }
    state ^= state >> 12;
    state ^= state << 25;
    state ^= state >> 27;
    return state * 0x2545F4914F6CDD1DULL;
}

inline double next_uniform_centered(uint64_t& state) {
    // 53 bits uniformes en [0, 1) menos 0.5 -> [-0.5, 0.5)
    const double u = static_cast<double>(next_u64(state) >> 11) * (1.0 / 9007199254740992.0);
    return u - 0.5;
}

inline int32_t quantize_tpdf_left_justified(
    double x,
    int prevent_clipping,
    uint16_t target_valid_bits,
    uint64_t& rng
) {
    if (prevent_clipping != 0) {
        if (x > 1.0) {
            x = 1.0;
        } else if (x < -1.0) {
            x = -1.0;
        }
    }

    double scale = 8388608.0;
    int64_t min_q = -8388608LL;
    int64_t max_q = 8388607LL;
    unsigned int shift = 8;

    if (target_valid_bits <= 16) {
        scale = 32768.0;
        min_q = -32768LL;
        max_q = 32767LL;
        shift = 16;
    } else if (target_valid_bits >= 32) {
        scale = 2147483648.0;
        min_q = -2147483648LL;
        max_q = 2147483647LL;
        shift = 0;
    }

    const double dither = next_uniform_centered(rng) + next_uniform_centered(rng);
    const double v = x * scale + dither;
    int64_t q = static_cast<int64_t>(v >= 0.0 ? (v + 0.5) : (v - 0.5));
    if (q < min_q) {
        q = min_q;
    } else if (q > max_q) {
        q = max_q;
    }

    const uint32_t u = static_cast<uint32_t>(static_cast<int32_t>(q));
    return static_cast<int32_t>(u << shift);
}

double bessel_i0(double x) {
    double sum = 1.0;
    double term = 1.0;
    const double half_x = 0.5 * x;
    for (int k = 1; k <= 32; ++k) {
        term *= (half_x / static_cast<double>(k));
        const double t2 = term * term;
        sum += t2;
        if (t2 < 1e-18 * sum) {
            break;
        }
    }
    return sum;
}

} // namespace

struct ThfiDsdDecimator {
    uint32_t dsd_rate;
    uint32_t pcm_rate;
    uint32_t channels;
    size_t bytes_per_out;
    size_t fir_bytes;
    uint8_t silence_byte;
    uint64_t rng_state;
    std::vector<float> byte_lut;   // fir_bytes * 256 (en float32: mitad de huella de caché L1/L2)
    std::vector<uint8_t> history;  // channels * fir_bytes
    std::vector<uint8_t> staging;  // buffer reutilizable contiguo para evitar memmove por muestra
};

extern "C" void thfi_dsp_f64_to_i32_tpdf(
    const double* in_f64,
    int32_t* out_i32,
    size_t count,
    double linear_gain,
    int prevent_clipping,
    uint16_t target_valid_bits,
    uint64_t* rng_state
) {
    if (!in_f64 || !out_i32 || !rng_state || count == 0) {
        return;
    }
    uint64_t rng = *rng_state;
    for (size_t i = 0; i < count; ++i) {
        const double x = in_f64[i] * linear_gain;
        out_i32[i] = quantize_tpdf_left_justified(x, prevent_clipping, target_valid_bits, rng);
    }
    *rng_state = rng;
}

extern "C" void thfi_dsp_i32_gain_tpdf(
    const int32_t* in_i32,
    int32_t* out_i32,
    size_t count,
    double linear_gain,
    int prevent_clipping,
    uint16_t target_valid_bits,
    uint64_t* rng_state
) {
    if (!in_i32 || !out_i32 || !rng_state || count == 0) {
        return;
    }
    uint64_t rng = *rng_state;
    const double scale_gain = linear_gain * kInvI32FullScale;
    for (size_t i = 0; i < count; ++i) {
        const double x = static_cast<double>(in_i32[i]) * scale_gain;
        out_i32[i] = quantize_tpdf_left_justified(x, prevent_clipping, target_valid_bits, rng);
    }
    *rng_state = rng;
}

extern "C" ThfiDsdDecimator* thfi_dsd_decimator_new(
    uint32_t dsd_rate,
    uint32_t pcm_rate,
    uint32_t channels,
    int lsb_first
) {
    if (dsd_rate == 0 || pcm_rate == 0 || channels == 0 || channels > kMaxChannels) {
        return nullptr;
    }
    if (dsd_rate % pcm_rate != 0) {
        return nullptr;
    }
    const uint32_t decim_bits = dsd_rate / pcm_rate;
    if (decim_bits != 16 && decim_bits != 32 && decim_bits != 64 &&
        decim_bits != 128 && decim_bits != 256 && decim_bits != 512) {
        return nullptr;
    }

    const size_t step = decim_bits / 8;
    // Múltiplo de 4 bytes: 64 B (512 taps) para 16x..128x, 128 B (1024 taps) para 256x, 256 B (2048 taps) para 512x.
    const size_t fir_bytes = std::max<size_t>(kMinFirBytes, step * 4);
    const size_t fir_taps = fir_bytes * 8;

    auto* dec = new ThfiDsdDecimator();
    dec->dsd_rate = dsd_rate;
    dec->pcm_rate = pcm_rate;
    dec->channels = channels;
    dec->bytes_per_out = step;
    dec->fir_bytes = fir_bytes;
    dec->silence_byte = (lsb_first != 0) ? kDsdSilenceLsb : kDsdSilenceMsb;
    dec->rng_state = 0xD1B54A32D192ED03ULL;
    dec->byte_lut.resize(fir_bytes * 256);
    dec->history.resize(static_cast<size_t>(channels) * fir_bytes);
    dec->staging.reserve(fir_bytes + 8192);

    // Diseñar filtro FIR paso bajo simétrico con ventana Kaiser (beta = 8.6)
    // y corte en 24 kHz (o 0.42 * pcm_rate si pcm_rate es menor).
    const double cutoff_hz = std::min(24000.0, 0.42 * static_cast<double>(pcm_rate));
    const double fc = cutoff_hz / static_cast<double>(dsd_rate);
    const double beta = 8.6;
    const double i0_beta = bessel_i0(beta);
    const double m = static_cast<double>(fir_taps - 1);

    std::vector<double> taps(fir_taps);
    double sum = 0.0;
    for (size_t k = 0; k < fir_taps; ++k) {
        const double n = static_cast<double>(k) - 0.5 * m;
        const double sinc = (std::fabs(n) < 1e-12)
            ? (2.0 * fc)
            : (std::sin(2.0 * kPi * fc * n) / (kPi * n));
        const double r = (2.0 * static_cast<double>(k) / m) - 1.0;
        const double arg = std::max(0.0, 1.0 - r * r);
        const double w = bessel_i0(beta * std::sqrt(arg)) / i0_beta;
        taps[k] = sinc * w;
        sum += taps[k];
    }
    if (sum > 0.0) {
        for (size_t k = 0; k < fir_taps; ++k) {
            taps[k] /= sum;
        }
    }

    // Precalcular LUT de 8 bits por posición de byte, incorporando `lsb_first` directamente
    // para eliminar por completo la inversión de bits por byte en tiempo de reproducción.
    for (size_t b = 0; b < fir_bytes; ++b) {
        const size_t base = b * 8;
        float* row = &dec->byte_lut[b * 256];
        for (int val = 0; val < 256; ++val) {
            double acc = 0.0;
            for (int bit = 0; bit < 8; ++bit) {
                const int mask = (lsb_first != 0) ? (1 << bit) : (1 << (7 - bit));
                const double s = (val & mask) ? 1.0 : -1.0;
                acc += s * taps[base + static_cast<size_t>(bit)];
            }
            row[val] = static_cast<float>(acc);
        }
    }

    thfi_dsd_decimator_reset(dec);
    return dec;
}

extern "C" void thfi_dsd_decimator_reset(ThfiDsdDecimator* dec) {
    if (!dec) {
        return;
    }
    std::fill(dec->history.begin(), dec->history.end(), dec->silence_byte);
}

extern "C" void thfi_dsd_decimator_free(ThfiDsdDecimator* dec) {
    delete dec;
}

namespace {

inline void convolve_channel_staging(
    const uint8_t* work,
    const float* lut,
    size_t fir_bytes,
    size_t step,
    size_t frames,
    uint32_t ch_count,
    uint32_t c,
    int32_t* out_i32,
    uint64_t& rng
) {
    for (size_t f = 0; f < frames; ++f) {
        const uint8_t* win = work + f * step;
        float acc0 = 0.0f;
        float acc1 = 0.0f;
        float acc2 = 0.0f;
        float acc3 = 0.0f;
        for (size_t b = 0; b < fir_bytes; b += 4) {
            acc0 += lut[(b + 0) * 256 + win[b + 0]];
            acc1 += lut[(b + 1) * 256 + win[b + 1]];
            acc2 += lut[(b + 2) * 256 + win[b + 2]];
            acc3 += lut[(b + 3) * 256 + win[b + 3]];
        }

        const double scaled =
            static_cast<double>((acc0 + acc1) + (acc2 + acc3)) * kSacdGain;
        out_i32[f * ch_count + c] = quantize_tpdf_left_justified(scaled, 1, 24, rng);
    }
}

} // namespace

extern "C" size_t thfi_dsd_decimator_process(
    ThfiDsdDecimator* dec,
    const uint8_t* planar_bytes,
    size_t stride_bytes_per_ch,
    size_t valid_bytes_per_ch,
    int32_t* out_i32,
    size_t max_out_frames
) {
    if (!dec || !planar_bytes || !out_i32 || valid_bytes_per_ch < dec->bytes_per_out) {
        return 0;
    }

    const size_t step = dec->bytes_per_out;
    const size_t fir_bytes = dec->fir_bytes;
    const size_t hist_keep = fir_bytes - step;
    const size_t possible_frames = valid_bytes_per_ch / step;
    const size_t frames = std::min(possible_frames, max_out_frames);
    if (frames == 0) {
        return 0;
    }

    const size_t consumed_bytes = frames * step;
    const size_t total_staging = hist_keep + consumed_bytes;
    if (dec->staging.size() < total_staging) {
        dec->staging.resize(total_staging);
    }

    uint8_t* work = dec->staging.data();
    const float* lut = dec->byte_lut.data();
    const uint32_t ch_count = dec->channels;
    uint64_t rng = dec->rng_state;

    for (uint32_t c = 0; c < ch_count; ++c) {
        uint8_t* hist = &dec->history[static_cast<size_t>(c) * fir_bytes];
        std::memcpy(work, hist + step, hist_keep);
        const uint8_t* src = planar_bytes + static_cast<size_t>(c) * stride_bytes_per_ch;
        std::memcpy(work + hist_keep, src, consumed_bytes);
        std::memcpy(hist, work + total_staging - fir_bytes, fir_bytes);

        convolve_channel_staging(work, lut, fir_bytes, step, frames, ch_count, c, out_i32, rng);
    }

    dec->rng_state = rng;
    return frames;
}

extern "C" size_t thfi_dsd_decimator_process_interleaved(
    ThfiDsdDecimator* dec,
    const uint8_t* interleaved_bytes,
    size_t valid_clusters,
    int32_t* out_i32,
    size_t max_out_frames
) {
    if (!dec || !interleaved_bytes || !out_i32 || valid_clusters < dec->bytes_per_out) {
        return 0;
    }

    const size_t step = dec->bytes_per_out;
    const size_t fir_bytes = dec->fir_bytes;
    const size_t hist_keep = fir_bytes - step;
    const size_t possible_frames = valid_clusters / step;
    const size_t frames = std::min(possible_frames, max_out_frames);
    if (frames == 0) {
        return 0;
    }

    const size_t consumed_bytes = frames * step;
    const size_t total_staging = hist_keep + consumed_bytes;
    if (dec->staging.size() < total_staging) {
        dec->staging.resize(total_staging);
    }

    uint8_t* work = dec->staging.data();
    const float* lut = dec->byte_lut.data();
    const uint32_t ch_count = dec->channels;
    uint64_t rng = dec->rng_state;

    for (uint32_t c = 0; c < ch_count; ++c) {
        uint8_t* hist = &dec->history[static_cast<size_t>(c) * fir_bytes];
        std::memcpy(work, hist + step, hist_keep);

        uint8_t* dst = work + hist_keep;
        if (ch_count == 2) {
            for (size_t i = 0; i < consumed_bytes; ++i) {
                dst[i] = interleaved_bytes[i * 2 + c];
            }
        } else {
            const size_t stride = static_cast<size_t>(ch_count);
            for (size_t i = 0; i < consumed_bytes; ++i) {
                dst[i] = interleaved_bytes[i * stride + c];
            }
        }

        std::memcpy(hist, work + total_staging - fir_bytes, fir_bytes);
        convolve_channel_staging(work, lut, fir_bytes, step, frames, ch_count, c, out_i32, rng);
    }

    dec->rng_state = rng;
    return frames;
}
