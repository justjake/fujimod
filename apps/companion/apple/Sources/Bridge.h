#include <stdbool.h>
void *fm_receiver_new(void);
void fm_receiver_stop(const void *receiver);
void fm_receiver_free(void *receiver);
void fm_receive(const void *receiver, const char *options, void *context,
                bool (*callback)(void *context, const char *json));
