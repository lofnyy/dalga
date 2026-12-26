/* VERSION is set when compiling, so that the programs of the two versions differ as well. */
#include <stdio.h>
#include "swarmpatch.h"
#ifdef _WIN32
#include <windows.h>
#define WAIT() Sleep(100)
#else
#include <unistd.h>
#define WAIT() usleep(100000)
#endif

int main(int argc, char **argv) {
    char server[256], key[80];
    int running, i;
    FILE *f = fopen("config.txt", "r");
    if (argc < 2 || !f || fscanf(f, "%255s %79s", server, key) != 2) return 2;
    fclose(f);
    running = swarmpatch_start(argv[1], server, key, NULL);
    f = fopen("log.txt", "a");
    fprintf(f, "version %d running %d notice %d\n", VERSION, running, swarmpatch_notice() != NULL);
    for (i = 0; VERSION == 1 && i < 400; i++) {
        if (swarmpatch_ready() && swarmpatch_restart()) { fprintf(f, "restart\n"); break; }
        WAIT();
    }
    fclose(f);
    swarmpatch_stop();
    return 0;
}
