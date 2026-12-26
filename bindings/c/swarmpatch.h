/* SwarmPatch: an updater that you embed in your program.
 *
 * Put swarmpatch.dll (Linux: libswarmpatch.so, macOS: libswarmpatch.dylib) next to your program.
 * Your users don't need to install anything else.
 *
 *     int main(void) {
 *         const char *text;
 *         swarmpatch_start("my-app", "https://updates.example.com", "PUBLIC_KEY", NULL);
 *         text = swarmpatch_notice();
 *         if (text) show_to_user(text);
 *         ... your program ...
 *         swarmpatch_stop();
 *     }
 *
 * All text is UTF-8. The functions can be called from any thread, and none of them ever stops your
 * program; if something goes wrong, the "error" field of swarmpatch_status() tells you why.
 */
#ifndef SWARMPATCH_H
#define SWARMPATCH_H
#ifdef __cplusplus
extern "C" {
#endif

/* Call this first, before your program opens any of its own files. If dir is NULL, the folder of
 * the running program is used. If a version is waiting to be installed, installs it and reopens
 * the program. Returns 1 if updates are on, 0 if they are off (your program still works). */
int swarmpatch_start(const char *app, const char *server, const char *public_key, const char *dir);

/* The sharing notice, which you have to show to the user. Returned once per installation, then NULL.
 * No files are sent over the user's connection before you have fetched this text. */
const char *swarmpatch_notice(void);

/* The sharing switch in your settings. 0: uploads stop immediately; updates still arrive. */
void swarmpatch_set_sharing(int on);

/* Upload limit in KiB/s. 1024 by default; 0 means no limit. */
void swarmpatch_set_upload_limit(int kib);

/* JSON: state (off, checking, up_to_date, waiting, downloading, ready, error), version, new_version,
 * notes, critical, downloaded, total, from_server, from_peers, peers, uploaded, sharing, notice, error. */
const char *swarmpatch_status(void);

/* 1: a new version was downloaded and verified; it is installed when the program closes. */
int swarmpatch_ready(void);

/* For an "Update now" button. If this returns 1, close the program as usual; it is updated and reopened. */
int swarmpatch_restart(void);

/* Call this when the program closes. */
void swarmpatch_stop(void);

/* Only for programs that run through an interpreter (such as Python in a virtual environment), on
 * Windows: the executable and the full command line that reopen the program. */
void swarmpatch_set_restart_command(const char *program, const char *command);

/* A returned text is valid until the same thread calls swarmpatch_status or swarmpatch_notice again. */

#ifdef __cplusplus
}
#endif
#endif
