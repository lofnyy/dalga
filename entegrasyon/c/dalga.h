/* Dalga: programınızın içine gömülen güncelleyici.
 *
 * dalga.dll (Linux: libdalga.so, macOS: libdalga.dylib) dosyasını programınızın yanına koyun.
 * Kullanıcının başka hiçbir şey yüklemesi gerekmez.
 *
 *     int main(void) {
 *         dalga_baslat("oyunum", "https://guncelle.ornek.com", "ACIK_ANAHTAR", NULL);
 *         const char *bilgi = dalga_bildirim();
 *         if (bilgi) kullaniciya_goster(bilgi);
 *         ... programınız ...
 *         dalga_kapat();
 *     }
 *
 * Bütün metinler UTF-8'dir. İşlevler her iş parçacığından çağrılabilir ve hiçbiri programınızı
 * durdurmaz; bir şey ters giderse nedeni dalga_durum() içindeki "hata" alanındadır.
 */
#ifndef DALGA_H
#define DALGA_H
#ifdef __cplusplus
extern "C" {
#endif

/* Programın en başında, dosyalarınızı açmadan önce çağırın. klasor NULL ise çalışan programın
 * klasörü kullanılır. Kurulmayı bekleyen sürüm varsa onu kurup programı yeniden açar.
 * 1: çalışıyor, 0: güncelleme kapalı (programınız yine de çalışır). */
int dalga_baslat(const char *uygulama, const char *sunucu, const char *anahtar, const char *klasor);

/* Kullanıcıya göstermeniz gereken paylaşım bilgisi. Her kurulumda bir kez dolu döner, sonra NULL.
 * Bu metni almadığınız sürece kullanıcının internetinden kimseye dosya gönderilmez. */
const char *dalga_bildirim(void);

/* Ayarlardaki paylaşım düğmesi. 0: başkalarına yükleme hemen durur, güncellemeler yine gelir. */
void dalga_paylasim(int acik);

/* Yükleme sınırı, KiB/sn. Başlangıçta 1024; 0 sınırsız. */
void dalga_yukleme_siniri(int kib);

/* JSON: durum (kapali, kontrol, guncel, bekliyor, iniyor, hazir, hata), surum, yeni_surum, notlar,
 * acil, inen, toplam, sunucudan, kullanicilardan, bagli, gonderilen, paylasim, bildirim, hata. */
const char *dalga_durum(void);

/* 1: yeni sürüm indi, SHA-256 ile doğrulandı ve program kapanınca kurulacak. */
int dalga_hazir(void);

/* "Şimdi güncelle" düğmesi. 1 dönerse programı her zamanki gibi kapatın; kurulup yeniden açılır. */
int dalga_yeniden_baslat(void);

/* Program kapanırken çağırın. */
void dalga_kapat(void);

/* Yalnızca bir yorumlayıcıyla (ör. sanal ortamdaki Python) çalışan programlar için, Windows'ta:
 * programı yeniden açacak dosya ve tam komut satırı. */
void dalga_yeniden_acma_komutu(const char *program, const char *komut);

/* Dönen metinler, aynı iş parçacığında dalga_durum ya da dalga_bildirim yeniden çağrılana kadar geçerlidir. */

#ifdef __cplusplus
}
#endif
#endif
