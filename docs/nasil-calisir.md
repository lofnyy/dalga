# Nasıl çalışır?

<img src="gorsel/adimlar.svg" alt="1: sunucu ilk gruba verir. 2: ilk grup paylaşır. 3: herkes birbirinden alır." width="100%">

## Kim nereden indirir?

Programın her kopyası sunucuyla kısa mesajlaşır: hangi sürümde olduğunu, paylaşıp paylaşmadığını söyler. Yeni sürüm çıkınca
açık programlar birkaç saniye içinde haber alır.

1. **İlk grup.** Paylaşan kullanıcıların en yüksek puanlı yüzde 5'i (en az 3 kişi) sürümü sunucudan indirir.
   Puan, programın açık kaldığı saat ile paylaşılan her GB için 2 saatin toplamıdır. İki haftada yarıya iner; böylece eskiden
   çok paylaşmış biri sonsuza dek önde kalmaz.
2. **Yayılma.** Diğerleri eldeki parçaları bu gruptan, sonra da birbirinden alır. İndirmesi sürenler ellerindeki parçaları
   paylaşmaya başlamış olur.
3. **Kimse geride kalmaz.** Kullanıcılardan indirmesi yavaş kalana ya da kimseye bağlanamayana sunucu da açılır. `--acil` ile
   yayınlanan sürümleri herkes hemen sunucudan da alabilir.

Yüzdeyi, en az kişi sayısını, paylaşımın ağırlığını ve bekleme sürelerini [sunucu ayarlarından](yayinlama.md#sunucu-ayarları)
değiştirebilirsiniz.

## Neden az veri iner?

Dosyalar içeriklerine göre 128 KB ile 2 MB arasında parçalara bölünür. Dosyanın ortasına veri eklense bile sonraki parçalar aynı
kalır, yani yalnızca gerçekten değişen kısım iner. Kullanıcının diskinde zaten bulunan parçalar indirilmez.

## Kullanıcılar birbirini nasıl bulur?

Program, internetten görünen adresini STUN sunucularına sorar ve Dalga sunucusuna bildirir. İki kullanıcı aynı anda birbirine
küçük paketler göndererek ev yönlendiricilerindeki yolu açar; kapı yönlendirmesi gerekmez. Aynı evdeki bilgisayarlar yerel ağdan
bağlanır, bu adresler evin dışındakilere verilmez.

Bağlantı kurulamıyorsa (örneğin iki kullanıcı da mobil internetteyse) o ikisi birbirinden indiremez; başka kullanıcılardan ya da
sunucudan indirir. Aktarma sunucusu yoktur.

## Kullanıcının interneti neden tıkanmaz?

Gönderen taraf, hattında biriken gecikmeyi sürekli ölçer. Fazladan gecikme 30 milisaniyeye yaklaşınca yükleme hızını düşürür,
hat boşalınca artırır; bu yüzden oyun ya da görüntülü konuşma sürerken de yükleme yapılabilir. Hız ayrıca saniyede 1024 KiB ile
sınırlıdır ve bu sınır `yukleme_siniri` ile değişir.

Benzetilmiş bir ağda 40 Mbit'lik hattan altı kişi birden indirdiğinde hatta eklenen gecikme 35 milisaniye dolayında kaldı
([`ag.rs`](../crates/dalga/tests/ag.rs)).

## Güven

```
gizli anahtar (yalnızca sizde)
   └─ sürüm listesinin imzası (Ed25519)
        └─ her dosyanın ve her parçanın SHA-256'sı
             └─ diske yazılan veri
```

- Programınızın içindeki açık anahtar, listenin sizden geldiğini doğrular. Sunucu da kullanıcılar da listeyi değiştiremez.
- Kullanıcılardan ya da sunucudan gelen her parça, SHA-256'sı listedekiyle tutmazsa atılır. Bozuk veri gönderen kullanıcıyla
  bağlantı kesilir.
- Kurulumdan önce bütün dosyalar diskten yeniden okunup bir kez daha karşılaştırılır.
- Eski bir sürümün listesi yeniden gönderilirse reddedilir.

Kullanıcılar arasındaki veri şifrelenmez; bunlar zaten herkese verdiğiniz program dosyalarıdır.

## Kurulum

Yeni sürüm program çalışırken `.dalga` klasöründe hazırlanır, dosyalar program kapanınca değiştirilir.

- **Windows** açık dosyaların üzerine yazdırmaz. Kütüphane bu yüzden kendi kopyasını Windows'un `rundll32.exe` aracıyla
  çalıştırır; kopya programın kapanmasını bekler, dosyaları değiştirir ve istendiyse programı yeniden açar.
- **Linux ve macOS**'ta kurulum programın kendi içinde yapılır.

Her adım günlüğe yazılır. Elektrik kesilse bile bir sonraki açılışta ya tamamen eski ya tamamen yeni sürüm bulunur. Testler
kurulumu her adımında yarıda keserek bunu dener.

Elle değiştirilmiş bir dosyanın üzerine yazılacaksa eski hâli `.dalga/degisen` klasöründe saklanır (64 MB'a kadar).

## Gizlilik

| Nerede? | Ne tutulur? |
|---|---|
| Kullanıcının bilgisayarında | `.dalga` klasörü: rastgele üretilmiş bir kimlik, paylaşım tercihi, inmekte olan sürüm |
| Sunucunuzda | Kimliğin özeti, sürümü, programın açık kaldığı süre, hangi kimlikten kaç bayt indirdiği, internet ve yerel ağ adresleri. Adresler bir gün, kullanıcı kaydı 90 gün görünmeyince silinir. |
| Diğer kullanıcılarda | Paylaşan ya da indiren kullanıcının IP adresi, bağlandığı kişilerce görülebilir |
| STUN sunucularında | İnternet adresini öğrenmek için Cloudflare ve Google'a küçük bir istek gider; `--stun` ile kendi sunucunuzu yazabilirsiniz |

Ad, e-posta ya da kullanım bilgisi toplanmaz. Paylaşım bilgisini göstermek ve ülkenizin kurallarına (KVKK, GDPR) uymak
programı dağıtanın sorumluluğundadır.

## Kaynak kodu

| Klasör | İçinde ne var? |
|---|---|
| `crates/dalga` | Programlara gömülen kütüphane: `net` (kullanıcılar arası taşıma), `download`, `apply` (kurulum), `engine` (karar), `capi` ve `node` (dillere açılan kapılar) |
| `crates/yayinci` | `dalga-yayinci`: yayınlama, sunucu, ilk grubun seçimi (`db`) |
| `crates/core` | İkisinin ortak parçaları: imzalı liste, SHA-256, mesajlar |
| `entegrasyon` | Dillerin dosyaları |
| `deneme`, `araclar` | Gerçek programlarla denemeler; derleme ve paketleme |
