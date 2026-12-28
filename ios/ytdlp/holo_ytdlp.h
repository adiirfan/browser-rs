#ifndef HOLO_YTDLP_H
#define HOLO_YTDLP_H
#include <stddef.h>

// What the app lends to yt-dlp. Called from yt-dlp's own threads.
typedef struct {
    void (*event)(const char *json);
    // Repacks stream pieces into one MP4. Returns NULL, or what went wrong (freed with free()).
    char *(*repack)(const char *const *inputs, size_t count, const char *out);
} HoloYtHost;

// Starts Python on the first call, then runs the job. Returns at once; answers come through host->event.
__attribute__((visibility("default")))
void holo_ytdlp_job(const HoloYtHost *host, const char *bundle_dir, const char *work_dir, const char *job_json);

#endif
