# Dalga

Oyunlar ve masaüstü uygulamaları için, güncellemeleri kullanıcıların birbirine dağıttığı güncelleme sistemi.
Her motor ve dille çalışır (Unity, Godot, Unreal, Electron...).

1. Yeni sürüm çıkar. Çevrimiçi olup paylaşımı açık kullanıcılardan **en çok çevrimiçi kalan ve en çok paylaşan** küçük bir grup onu sunucudan indirir.
2. Geri kalan herkes parçaları bu gruptan ve birbirinden indirir. Yarısını indirmiş biri bile elindekini paylaşır.
3. Eşlerden indiremeyen kimse güncellemesiz kalmaz: süre dolunca sunucu ona da açılır.

| Parça | Görevi |
|---|---|
| `dalga-server` | Sürüm yayınlar; kimin nereden indireceğine karar verir |
| `dalga` | Oyunla birlikte dağıtılır; indirir, paylaşır, kurar |
| `entegrasyon/unity` | İsteğe bağlı Unity bileşeni |

## Projenize ekleyin

Kod yazmanız gereken tek yer paylaşım bildirimidir (5. adım).

**1. Programları alın.** Hazır paket varsa [Releases](https://github.com/lofnyy/dalga/releases) sayfasından indirin. Yoksa
[Rust](https://rustup.rs) kurup `cargo build --release` çalıştırın; programlar `target/release` içinde oluşur.

**2. Anahtar üretin** (bir kez):

```
dalga-server keygen dalga.secret
```

`dalga.secret` güncellemelerinizi imzalar. **Yedekleyin, sunucuya koymayın, depoya eklemeyin.** Kaybederseniz yeni sürüm
yayınlayamazsınız; çalan kişi oyuncularınıza istediği programı kurabilir.

**3. Derlenmiş oyununuzun klasörüne**, `Oyunum.exe` dosyasının yanına, `dalga.exe` programını ve şu `dalga.json` dosyasını koyun:

```json
{
  "app": "oyunum",
  "server": "https://guncelleme.ornek.com",
  "public_key": "keygen çıktısındaki public_key",
  "launch": "Oyunum.exe"
}
```

İsteğe bağlı: `upload_kib` (yükleme sınırı, KiB/sn; varsayılan 1024, 0 sınırsız) ve
`relay` (`default`, `disabled` ya da kendi iroh relay adresleriniz).

**4. Kısayolu değiştirin.** `Oyunum.exe` yerine `dalga.exe play` komutunu açsın. Oyun hemen başlar, güncelleme arkada iner,
oyun kapanınca kurulur.

**5. Paylaşım bildirimini gösterin.** Paylaşım açık geldiği için kullanıcıya söylemeniz gerekir.

- **Unity:** Package Manager → + → *Install package from git URL*:
  `https://github.com/lofnyy/dalga.git?path=/entegrasyon/unity`.
  Bir nesneye `DalgaGuncelleyici` ekleyip olaylarına bağlanın:

  ```csharp
  var dalga = GetComponent<DalgaGuncelleyici>();
  // Penceredeki "Tamam" PaylasimAyarla(true), "Kapat" PaylasimAyarla(false) çağırsın.
  dalga.PaylasimBildirimi += metin => PencereAc(metin);
  dalga.DurumDegisti += d => cubuk.value = d.Oran;
  // "Şimdi güncelle" düğmesi:
  if (dalga.GuncellemeHazir) dalga.YenidenBaslat();
  ```
- **Godot, Unreal, Electron ve diğerleri:** `.dalga/status.json` dosyasını okuyun; ayrıntısı [Oyundan konuşma](#oyundan-konuşma) bölümünde.

**6. Sunucuyu çalıştırıp sürümü yayınlayın;** sonraki iki bölüm. Yeni sürümün klasöründe de `dalga.exe` ve `dalga.json` bulunmalı.

## Yayınlama

```
dalga-server publish ./Derleme --app oyunum --version 1.2.0 --notes "Yeni harita"
```

`data/releases` klasörünü sunucuya kopyalayın: **önce `chunks`, sonra `manifests`**. Sunucu yeni sürümü kendisi fark eder.
`--critical` acil düzeltmeler içindir: herkes beklemeden sunucudan da indirebilir (sunucu trafiği artar).

## Sunucu

```
dalga-server run --data data --listen 127.0.0.1:8787
dalga-server stats oyunum
```

Önüne HTTPS ve IP başına istek sınırı koyan bir ters vekil (Caddy, nginx) yerleştirin.

| Ayar | Varsayılan | |
|---|---|---|
| `--seed-percent` | 5 | Paylaşanların yüzde kaçı ilk grupta olsun |
| `--min-seeds` | 3 | İlk grubun en küçük boyu |
| `--max-wait-secs` | 1800 | Paylaşan kimse yoksa en uzun bekleme |
| `--stall-secs` | 120 | Eşlerden indirmesi yavaş kalana sunucunun açılma süresi |
| `--max-rescue` | 50 | İlk grup dışında aynı anda sunucudan indirebilecek kişi |

Puan = çevrimiçi saat + paylaşılan GB × 2; 14 günde yarılanır. Çevrimiçi süreyi sunucu ölçer, paylaşımı indirenler bildirir.

## Oyundan konuşma

Oyun, kurulum klasöründeki `.dalga` içinde dosya okuyup yazar. Unity'de `DalgaGuncelleyici.cs` bunu sizin için yapar.

- `status.json` (oku): `{"status":{"event":"progress","done":..,"total":..},"share":true,"sharing_notice":"..."}`.
  Olaylar: `up_to_date`, `update_found`, `waiting`, `progress`, `ready`, `applied`, `error`
- `settings.json` (yaz): `{"share":false,"notice_seen":true}`
- `restart` (boş dosya yaz, sonra oyunu kapat): güncelleme kurulur ve oyun yeniden açılır

**`sharing_notice` boş değilse metni kullanıcıya gösterin** ve ayarlara bir paylaşım düğmesi koyun. Paylaşım açık geldiği için
kullanıcı IP adresinin görülebildiğini ve internetinin kullanıldığını bilmelidir. Kendi ülkenizin veri koruma kurallarını
(KVKK, GDPR) ayrıca kontrol edin.

Kendi başlatıcınız varsa `dalga update --launch Oyunum.exe`, `dalga agent` ve `dalga apply` komutlarını kullanın;
her satırda bir JSON olayı yazarlar.

Bozulan ya da silinen dosyalar için `dalga repair` komutu yalnızca bozuk parçaları yeniden indirir (oyun kapalıyken).

## Güvenlik

- Sürüm listesi ed25519 ile imzalı, her parça BLAKE3 ile doğrulanır. Ne eşler ne de ele geçirilmiş bir sunucu değiştirilmiş dosya kurdurabilir.
- Bozuk veri gönderen eş o indirme boyunca engellenir. Eski sürüme döndürme reddedilir.
- Eşler arası bağlantı şifrelidir. Yalnızca uygulamanın kendi dosyaları paylaşılır.
- Kurulum yarıda kesilirse sonraki açılışta eski sürüm geri gelir. Yalnızca eski sürümün kendi dosyaları silinir, kayıtlara dokunulmaz.

## Sınırlar

- Oyun klasörü yazılabilir olmalı; `Program Files` altında yönetici izni gerekir. `%LOCALAPPDATA%\Programs` uygundur.
- Paylaşımı kapatan kullanıcının IP adresi, dosya indirdiği eşlere yine görünür.
- `relay: default`, NAT arkasındakiler için iroh'un ortak sunucularını kullanır. Ciddi kullanımda kendi relay'inizi kurun.
- İmzasız `.exe` dosyaları için Windows SmartScreen ya da güvenlik duvarı uyarı gösterebilir; `dalga.exe`'yi kod imzalama sertifikasıyla imzalayın.
- Mobil ve konsol desteklenmez; oralarda mağazanın güncelleme sistemi zorunludur.

## Test

- `cargo test --workspace`: birim ve uçtan uca testler
- `cargo run --release -p dalga-server --example yuk -- 20000`: 20 bin çevrimiçi kullanıcıyla sunucu yükü
- GitHub Actions'taki `internet` iş akışı: ayrı ağlardaki Linux, Windows ve macOS makineleri arasında gerçek dağıtım (macOS isteğe bağlı)

## Lisans

[MIT](LICENSE)
