/* SURUM derlerken verilir; böylece iki sürümün programı da farklı olur. */
#include <stdio.h>
#include "dalga.h"
#ifdef _WIN32
#include <windows.h>
#define BEKLE() Sleep(100)
#else
#include <unistd.h>
#define BEKLE() usleep(100000)
#endif

int main(int argc, char **argv) {
    char adres[256], anahtar[80];
    int acik, i;
    FILE *f = fopen("ayar.txt", "r");
    if (argc < 2 || !f || fscanf(f, "%255s %79s", adres, anahtar) != 2) return 2;
    fclose(f);
    acik = dalga_baslat(argv[1], adres, anahtar, NULL);
    f = fopen("log.txt", "a");
    fprintf(f, "surum %d calisiyor %d bildirim %d\n", SURUM, acik, dalga_bildirim() != NULL);
    for (i = 0; SURUM == 1 && i < 400; i++) {
        if (dalga_hazir() && dalga_yeniden_baslat()) { fprintf(f, "yeniden baslat\n"); break; }
        BEKLE();
    }
    fclose(f);
    dalga_kapat();
    return 0;
}
