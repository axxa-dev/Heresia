#ifndef HERESIA_PLUGIN_V1_H
#define HERESIA_PLUGIN_V1_H

#include <stdint.h>

#define HERESIA_MAX_FRAME_BYTES (512u * 1024u)
#define HERESIA_MAX_OPERATION_FRAME_BYTES (HERESIA_MAX_FRAME_BYTES + 16u * 1024u)
#define HERESIA_MAX_EVENT_FRAME_BYTES (12u * 1024u * 1024u + 128u * 1024u)
#ifdef _WIN32
#define HERESIA_PLUGIN_EXPORT __declspec(dllexport)
#else
#define HERESIA_PLUGIN_EXPORT __attribute__((visibility("default")))
#endif

#ifdef __cplusplus
extern "C" {
#endif

/* Read a JSON event without LF. Returns its size, zero at EOF, or -1 on failure.
 * If capacity is too small, returns -(required size + 1) without consuming the event. */
typedef int32_t (*heresia_receive_v1)(void *context, uint8_t *bytes, uint32_t capacity);
/* Write a nonempty JSON operation without LF. Returns zero or -1. */
typedef int32_t (*heresia_send_v1)(void *context, const uint8_t *bytes, uint32_t size);

/* Use callbacks on this thread only, with the original context and only until
 * this function returns. Return zero on success, nonzero on failure. */
HERESIA_PLUGIN_EXPORT int32_t heresia_plugin_main_v1(
    void *context, heresia_receive_v1 receive, heresia_send_v1 send);

#ifdef __cplusplus
}
#endif
#endif
