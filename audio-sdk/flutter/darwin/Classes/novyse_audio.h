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

nf_ctx *nf_create(const nf_config *config);

int32_t nf_process_s16_inplace(nf_ctx *ctx, float *buffer, uint32_t n_frames,
                               uint32_t n_channels);

int32_t nf_global_attach(nf_ctx *ctx);

int32_t nf_set_mode_global(uint32_t mode);

void nf_destroy(nf_ctx *ctx);

#ifdef __cplusplus
}  // extern "C"
#endif

#endif  // NOVYSE_AUDIO_H_
