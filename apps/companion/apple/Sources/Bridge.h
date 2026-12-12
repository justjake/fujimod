#include <stdbool.h>
void *fm_app_new(void);
void fm_app_free(void *app);
char *fm_dispatch(const void *app, const char *event);
void fm_frame_free(char *frame);
void *fm_receiver_new(void);
void fm_receiver_stop(const void *receiver);
void fm_receiver_free(void *receiver);
void fm_receive(const void *app, const void *receiver, const char *options, void *context,
                bool (*callback)(void *context, const char *json));
bool fm_gallery_action(const void *receiver, const char *json);
