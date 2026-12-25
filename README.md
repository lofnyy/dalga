# Dalga

Programınızın **içine gömülen** güncelleyici. Yeni sürümü kullanıcılar torrent gibi birbirinden indirir.

- Kullanıcı hiçbir şey yüklemez: programınızın yanında tek bir küçük dosya (`dalga.dll`, yaklaşık 750 KB) durur.
- Uygulama (`dalga-yayinci`) yalnızca programı yazıp yayınlayan kişidedir.
- İnen her parça, imzalı listedeki **SHA-256** ile karşılaştırılmadan diske yazılmaz.

## Nasıl çalışır?

1. Yeni sürümü önce, **en çok çevrimiçi kalan ve en çok paylaşan** küçük bir grup sunucudan indirir.
2. Geri kalan herkes parçaları bu gruptan ve birbirinden alır.
3. Kullanıcılardan indiremeyen olursa sunucu ona da açılır.
4. Güncelleme arkada iner, program kapanınca kurulur. Yalnızca değişen parçalar indirilir.

## Projenize ekleyin

**1. Derleyin.** [Rust](https://rustup.rs) kurup (Windows'ta Git Bash ile) çalıştırın; dosyalar `ikili` klasöründe oluşur:

```
bash araclar/derle.sh ikili
```

**2. Anahtar üretin** (bir kez):

```
ikili/dalga-yayinci anahtar
```

Ekrana yazdığı açık anahtarı kodunuza koyacaksınız. `dalga.secret` ise güncellemelerinizi imzalar: **yedekleyin, kimseye
vermeyin, sunucuya koymayın.** Kaybederseniz yeni sürüm yayınlayamazsınız.

**3. `dalga.dll` dosyasını programınızın yanına koyup başlangıçta çağırın.**

Python (`entegrasyon/python/dalga.py`):

```python
import dalga

dalga.baslat("programim", "https://guncelle.ornek.com", "ACIK_ANAHTAR")
metin = dalga.bildirim()
if metin:
    goster(metin)                    # 4. adım
```

Bu kadarı yeter: güncelleme arkada iner ve program kapanınca kurulur. "Şimdi güncelle" düğmesi de koymak isterseniz onu
`dalga.hazir()` doğru olunca açın; basılınca şunu çağırsın:

```python
def simdi_guncelle():
    if dalga.yeniden_baslat():
        pencere.destroy()            # her zamanki gibi kapatın; kurulup yeniden açılır
```

C# (`entegrasyon/csharp/Dalga.cs`):

```csharp
Dalga.Baslat("programim", "https://guncelle.ornek.com", "ACIK_ANAHTAR");
string metin = Dalga.Bildirim();
// Düğme: if (Dalga.YenidenBaslat()) Application.Exit();
```

`dalga.dll` derleme klasörüne kendiliğinden kopyalansın diye `.csproj` dosyanıza ekleyin:

```xml
<ItemGroup><None Include="dalga.dll" CopyToOutputDirectory="PreserveNewest" /></ItemGroup>
```

Node.js (`entegrasyon/node/dalga.js`): `require('./dalga')`; işlevler aynıdır.
C ve C++: `entegrasyon/c/dalga.h`. Rust: `crates/dalga/examples/basit.rs`.
C işlevi çağırabilen her dil `dalga.h`'deki işlevleri kullanabilir.

**Unity:** `bash entegrasyon/unity/paketle.sh ikili dalga-unity.tgz` ile paketi hazırlayın, Package Manager → + →
*Install package from tarball* ile ekleyin. İlk sahnedeki bir nesneye `DalgaGuncelleyici` bileşenini koyup üç alanı doldurun:

```csharp
var dalga = GetComponent<DalgaGuncelleyici>();
dalga.PaylasimBildirimi += metin => PencereAc(metin);
dalga.DurumDegisti += d => cubuk.value = d.Oran;
dalga.YenidenBaslat();                               // "Şimdi güncelle" düğmesi
```

**4. Bildirimi gösterin.** Paylaşım açık gelir, bu yüzden kullanıcı internetinin kullanıldığını ve IP adresinin
görülebildiğini bilmelidir. Programınız `bildirim()` metnini almadan kimseden dosya gönderilmez. Ayarlara bir paylaşım
düğmesi koyun (`paylasim`). Kendi ülkenizin kurallarını (KVKK, GDPR) ayrıca kontrol edin.

**5. Yayınlayın.**

```
ikili/dalga-yayinci yayinla ./Derleme --uygulama programim --surum 1.0.0
```

`./Derleme`, kullanıcıya vereceğiniz klasördür; kaynak kodunuzun durduğu klasörü değil, bir kopyasını yayınlayın.
Komut klasöre `dalga.surum` dosyasını ekler; programı kullanıcılara **bu dosyayla birlikte** verin. Yeni sürümde aynı
komutu yeni klasörle çalıştırmanız yeter. Kullanıcının değiştirdiği dosyaları `--koru ayarlar.ini` ile koruyun; acil
düzeltmelerde `--acil` kullanın. Linux ya da macOS programını Windows'ta yayınlıyorsanız `--calistirilabilir program` da
yazın. Windows, Linux ve macOS sürümlerini ayrı `--uygulama` adlarıyla yayınlayın.

## Sunucu

Programcının, internetten ulaşılabilen ve hep açık duran bir sunucusu olmalıdır; küçük bir VPS yeter.

```
dalga-yayinci sunucu
dalga-yayinci durum programim
```

`data/releases` klasörünü sunucuya kopyalayın (önce `chunks`), önüne HTTPS sağlayan bir ters vekil (Caddy, nginx) koyun.
Ayarlar için `dalga-yayinci sunucu --help`.

## Güvenlik

- Sürüm listesi ed25519 ile imzalıdır. Ne kullanıcılar ne de ele geçirilmiş bir sunucu değiştirilmiş dosya kurdurabilir.
- Bozuk veri gönderen kullanıcıyla bağlantı kesilir. Eski sürüme döndürme reddedilir.
- Kurulum yarıda kesilirse (elektrik gitse bile) sonraki açılışta düzeltilir. Listede olmayan dosyalara dokunulmaz.
- Elle değiştirilmiş bir dosyanın üzerine yazılırsa eski hâli `.dalga/degisen` klasöründe saklanır (64 MB'a kadar).

## Sınırlar

- Kullanıcılar arası veri imzalıdır ama **şifreli değildir**. Aktarma sunucusu da yoktur: ikisi de mobil internetteyse
  birbirine bağlanamaz, sunucudan indirir.
- Program klasörü yazılabilir olmalı; `Program Files` uygun değildir, `%LOCALAPPDATA%\Programs` uygundur.
- Windows'ta kurulum, kütüphanenin bir kopyasını Windows'un `rundll32.exe`'siyle çalıştırır. Bazı virüs programları bunu
  şüpheli bulabilir.
- Şimdilik yalnızca **Windows'ta** denendi. Linux, macOS, Electron ve PyInstaller için kod var ama henüz denenmedi.
- Mobil ve konsol desteklenmez.

## Test

- `cargo test --workspace`: birim, uçtan uca ve benzetilmiş internet testleri
- `bash deneme/programlar.sh ikili`: Python, Node.js, C ve C# programlarını gerçekten güncelletir

## Lisans

[MIT](LICENSE)
