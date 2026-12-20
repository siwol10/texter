// Rust 공통 코어의 C 인터페이스 (src/platform/macos/ffi.rs 와 짝).
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// ---- 애니메이션 엔진 ----
typedef struct TxEngine TxEngine;
TxEngine *tx_engine_new(void);
void tx_engine_free(TxEngine *e);
void tx_engine_set_delays(TxEngine *e, const uint32_t *delays_ms, size_t n);
void tx_engine_set_speed(TxEngine *e, double base, double min, double max);
bool tx_engine_key(TxEngine *e, double now);
bool tx_engine_timer(TxEngine *e, double now);
size_t tx_engine_frame(const TxEngine *e);
double tx_engine_next_deadline(const TxEngine *e);
int32_t tx_engine_phase(const TxEngine *e); // 0 대기 · 1 재생 · 2 마무리
bool tx_engine_stop(TxEngine *e);
double tx_engine_rate(const TxEngine *e, double now);
double tx_engine_mult(const TxEngine *e, double now);

// ---- 키 분류 ----
bool tx_key_counted(uint16_t keycode, bool cmd, bool ctrl, bool option, bool autorepeat);

// ---- 설정 ----
typedef struct {
    char character[256];
    char character_name[512];
    uint32_t scale_percent;
    bool has_position;
    int32_t pos_x;
    int32_t pos_y;
    double base_rate;
    double min_mult;
    double max_mult;
    bool autostart;
    bool paused;
    bool locked;
    bool hidden;
    bool has_settings_position;
    int32_t settings_x;
    int32_t settings_y;
    bool mouse_clicks; // v1.1: 마우스 왼쪽 · 오른쪽 클릭에도 반응
} TxConfig;

bool tx_config_dir(char *out, size_t cap);
void tx_config_default(TxConfig *out);
int32_t tx_config_load(const char *dir, TxConfig *out); // 0 불러옴 · 1 없음 · 2 손상
bool tx_config_save(const char *dir, TxConfig *cfg);
bool tx_install_character(const char *dir, const uint8_t *bytes, size_t len, int32_t format,
                          char *name_out, size_t cap);
void tx_limits(double *out6);

// ---- 이미지 ----
typedef struct {
    uint32_t width;
    uint32_t height;
    size_t frames;
    int32_t format; // 0 GIF · 1 PNG · 2 WebP
} TxInfo;
typedef struct TxAnim TxAnim;
int32_t tx_image_probe(const uint8_t *bytes, size_t len, TxInfo *out, char *err, size_t cap);
TxAnim *tx_image_render(const uint8_t *bytes, size_t len, uint32_t w, uint32_t h);
void tx_anim_free(TxAnim *a);
uint32_t tx_anim_width(const TxAnim *a);
uint32_t tx_anim_height(const TxAnim *a);
size_t tx_anim_count(const TxAnim *a);
const uint8_t *tx_anim_pixels(const TxAnim *a, size_t i);
uint32_t tx_anim_delay_ms(const TxAnim *a, size_t i);
uint64_t tx_anim_bytes(const TxAnim *a);
uint8_t tx_anim_alpha(const TxAnim *a, size_t frame, uint32_t x, uint32_t y);
void tx_display_size(uint32_t w, uint32_t h, uint32_t scale, double backing, uint32_t *ow, uint32_t *oh);
uint32_t tx_initial_scale(uint32_t w, uint32_t h);
uint64_t tx_info_bytes_at(const TxInfo *info, uint32_t scale);
uint64_t tx_warn_bytes(void);

// ---- 아이콘 ----
void tx_icon_rgba(uint32_t size, bool template_, uint8_t *out);
