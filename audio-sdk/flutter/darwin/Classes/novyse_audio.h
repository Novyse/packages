#ifndef NOVYSE_AUDIO_H_
#define NOVYSE_AUDIO_H_

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct nf_ctx nf_ctx;

typedef struct nf_config {
  uint32_t mode;
  uint32_t in_rate;
  uint32_t in_channels;
  uint32_t target_rate;
  const char *model_dir;
} nf_config;

typedef struct nf_filters {
  float high_pass_hz;
  float high_pass_q;
  float gate_threshold_db;
  float gate_range_db;
  float gate_attack_ms;
  float gate_hold_ms;
  float gate_release_ms;
  float expander_threshold_db;
  float expander_ratio;
  float expander_range_db;
  float expander_attack_ms;
  float expander_hold_ms;
  float expander_release_ms;
  float keystroke_depth_db;
  float keystroke_hold_ms;
  float keystroke_sensitivity;
  float agc_target_db;
  float agc_max_db;
  uint32_t gate_enabled;
  uint32_t expander_enabled;
  uint32_t keystroke_enabled;
  uint32_t agc_enabled;
} nf_filters;

nf_ctx *nf_create(const nf_config *config);

int32_t nf_process_s16_inplace(nf_ctx *ctx, float *buffer, uint32_t n_frames,
                               uint32_t n_channels);

int32_t nf_global_attach(nf_ctx *ctx);

int32_t nf_set_mode_global(uint32_t mode);

int32_t nf_set_filters(nf_ctx *ctx, const nf_filters *filters);

int32_t nf_set_filters_global(const nf_filters *filters);

void nf_destroy(nf_ctx *ctx);

#ifdef __cplusplus
}  // extern "C"
#endif

#endif  // NOVYSE_AUDIO_H_
