#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
// Positive module width including the quiet zone. Negative results are input errors.
int32_t fm_pairing_qr(const uint8_t *ssid, size_t ssid_len, const uint8_t *password,
                      size_t password_len, const uint8_t *secret, uint8_t *out, size_t capacity);
void *fm_app_new(void);
void fm_app_free(void *app);
char *fm_dispatch(const void *app, const char *event, uint64_t history_version);
void fm_frame_free(char *frame);
void fm_restore_history(const void *app, const char *folder, const char *retry,
                        bool (*exists)(const char *asset));
bool fm_prepare_photo(void *publication, const char *asset, bool tagged);
void *fm_receiver_new(void);
void fm_receiver_stop(const void *receiver);
void fm_receiver_free(void *receiver);
void fm_receive(const void *app, const void *receiver, const char *options, void *context,
                bool (*callback)(void *context, const char *json, void *publication));
bool fm_gallery_action(const void *receiver, const char *json);
