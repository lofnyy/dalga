# Programınıza ekleme

[Python](#python) · [C#](#c) · [Unity](#unity) · [Node.js ve Electron](#nodejs-ve-electron) · [C ve C++](#c-ve-c) · [Rust](#rust) · [Diğer diller](#diğer-diller)

Hangi dili kullanırsanız kullanın adımlar aynıdır:

1. **Kütüphaneyi programınızın yanına koyun:** Windows'ta `dalga.dll`, Linux'ta `libdalga.so`, macOS'ta `libdalga.dylib`.
   Dosyalar [Releases](https://github.com/lofnyy/dalga/releases/latest) sayfasındaki `dalga-<sürüm>.zip` içindedir.
2. **`baslat`'ı en başta çağırın,** programınız kendi dosyalarını açmadan önce. Kurulmayı bekleyen bir sürüm varsa onu kurar
   ve programı yeniden açar.
3. **`bildirim` metnini kullanıcıya gösterin.** Paylaşım açık gelir ve kullanıcının internetini kullanır; bunu bilmesi
   gerekir. Programınız bu metni almadan kimseye dosya gönderilmez. Metin her kurulumda bir kez dolu döner; Türkçedir, isterseniz
   yerine kendi dilinizde yazdığınızı gösterin.
4. **Ayarlarınıza bir paylaşım düğmesi koyun** ve `paylasim` işlevine bağlayın. Kapatan kullanıcı güncellemeleri yine alır.

Bu kadarı yeter: güncelleme arkada iner ve program kapanınca kurulur. İsterseniz `hazir` doğru olunca bir "Şimdi güncelle"
düğmesi açın; basılınca `yeniden_baslat`'ı çağırıp programı her zamanki gibi kapatın.

`baslat`'a verdiğiniz üç değer:

| Değer | Nereden gelir? |
|---|---|
| Uygulama adı | Siz seçersiniz: `a-z`, `0-9`, `-` ve `_`. Yayınlarken `--uygulama` ile aynısını yazarsınız. |
| Sunucu adresi | Güncelleme sunucunuz, ör. `https://guncelle.ornek.com`. Denerken `http://127.0.0.1:8787` yazabilirsiniz. |
| Açık anahtar | `dalga-yayinci anahtar` komutunun yazdığı 64 haneli metin. |

Kütüphane bulunamazsa ya da sunucuya ulaşılamazsa programınız çalışmayı sürdürür. Nedeni `durum`'un `hata` alanında yazar.

## Python

`python/dalga.py` ve kütüphaneyi programınızın yanına koyun.

```python
import dalga

dalga.baslat("programim", "https://guncelle.ornek.com", "ACIK_ANAHTAR")
metin = dalga.bildirim()
if metin:
    goster(metin)                       # kendi pencereniz


def simdi_guncelle():                   # düğmeye bağlayın
    if dalga.yeniden_baslat():
        pencere.destroy()               # her zamanki gibi kapatın
```

**Kullanıcıda Python gerekmesin** istiyorsanız programı PyInstaller ile tek dosya yapın. Kullanıcıya `dist` klasörünü
verirsiniz, yayınlayacağınız klasör de odur.

```
pyinstaller --onefile --noconsole --add-binary "dalga.dll;." program.py
```

Linux ve macOS'ta noktalı virgül yerine iki nokta yazın: `"libdalga.so:."`. PyInstaller macOS'ta tek dosyanın yanına bir de `.app` klasörü
koyar; siz tek dosyayı dağıtın.

## C#

`csharp/Dalga.cs` dosyasını projenize, `dalga.dll` dosyasını proje klasörüne koyun. Kütüphanenin derleme klasörüne
kendiliğinden kopyalanması için `.csproj` dosyanıza ekleyin:

```xml
<ItemGroup><None Include="dalga.dll" CopyToOutputDirectory="PreserveNewest" /></ItemGroup>
```

`Main`'in ilk satırı:

```csharp
Dalga.Baslat("programim", "https://guncelle.ornek.com", "ACIK_ANAHTAR");
```

Pencereniz açılınca:

```csharp
string metin = Dalga.Bildirim();
if (metin != null) MessageBox.Show(metin);

dugme.Click += delegate { if (Dalga.YenidenBaslat()) Application.Exit(); };
```

**Kullanıcıda .NET gerekmesin** istiyorsanız programı tek dosya yapın ve oluşan `publish` klasörünü hem kullanıcıya verin hem yayınlayın:

```
dotnet publish -c Release -r win-x64 --self-contained -p:PublishSingleFile=true
```

.NET 5 ve sonrasıyla, .NET Framework 4.5 ve sonrasıyla çalışır. Kütüphane 64 bittir; .NET Framework projelerinde hedefi
`x64` seçin.

## Unity

1. Releases sayfasından `dalga-unity-<sürüm>.tgz` dosyasını indirin.
2. *Window → Package Manager → + → Install package from tarball* ile ekleyin.
3. İlk sahnedeki bir nesneye **Dalga Güncelleyici** bileşenini koyup üç alanı doldurun.
4. Paylaşım bilgisini ve ilerlemeyi gösterin:

```csharp
var dalga = GetComponent<DalgaGuncelleyici>();
dalga.PaylasimBildirimi += metin => PencereAc(metin);
dalga.DurumDegisti += d => { cubuk.value = d.Oran; dugme.interactable = dalga.GuncellemeHazir; };
dugme.onClick.AddListener(dalga.YenidenBaslat);      // "Şimdi güncelle"
ayar.onValueChanged.AddListener(dalga.PaylasimAyarla);
```

`PaylasimBildirimi`'ne abone olmazsanız paylaşım başlamaz ve herkes sunucudan indirir. Bileşen editörde çalışmaz; denemek için
oyunu derleyin ve Build klasörünü yayınlayın. Unity 2021.3 ve sonrası; Mono ve IL2CPP. Mobil ve konsol desteklenmez.

## Node.js ve Electron

`node/dalga.js` ve kütüphaneyi programınıza ekleyin. npm paketi ya da derleme gerekmez.

```js
const dalga = require('./dalga');

dalga.baslat('programim', 'https://guncelle.ornek.com', 'ACIK_ANAHTAR');
const metin = dalga.bildirim();
if (metin) goster(metin);

// "Şimdi güncelle" düğmesi (Node.js'te process.exit())
if (dalga.hazir() && dalga.yenidenBaslat()) app.quit();
```

Electron'da ana işlemde çağırın. Kütüphane `.asar` arşivinin içinden yüklenemediği için electron-builder ayarınıza
`"extraResources": ["dalga.dll"]` yazın. `electron .` ile geliştirirken güncelleme kapalıdır. Electron henüz denenmedi.

## C ve C++

```c
#include "dalga.h"

int main(void) {
    const char *metin;
    dalga_baslat("programim", "https://guncelle.ornek.com", "ACIK_ANAHTAR", NULL);
    metin = dalga_bildirim();
    if (metin) goster(metin);
    /* ... programınız ... */
    dalga_kapat();
    return 0;
}
```

Derleme:

```
cl program.c dalga.dll.lib                                          Visual C++
gcc program.c -L. -ldalga -Wl,-rpath,'$ORIGIN' -o program           Linux
cc program.c -L. -ldalga -Wl,-rpath,@executable_path -o program     macOS
```

`dalga_kapat`'ı program kapanırken siz çağırırsınız. "Şimdi güncelle" düğmesi: `if (dalga_yeniden_baslat())` programı kapatın.
Bütün metinler UTF-8'dir.

## Rust

Ayrı dosya gerekmez, güncelleyici programınızın içine derlenir.

```toml
[dependencies]
dalga = { git = "https://github.com/lofnyy/dalga", tag = "v0.2.0" }
```

```rust
fn main() {
    if let Err(neden) = dalga::baslat("programim", "https://guncelle.ornek.com", "ACIK_ANAHTAR", None) {
        eprintln!("güncelleme kapalı: {neden}");
    }
    if let Some(metin) = dalga::bildirim() { println!("{metin}"); }
    // ... programınız ...
    dalga::kapat();
}
```

## Diğer diller

C işlevi çağırabilen her dil (Go, Java, Delphi, Lua...) kütüphaneyi doğrudan kullanabilir; işlevler
[`dalga.h`](../entegrasyon/c/dalga.h) içindedir. Programınız Windows'ta bir yorumlayıcıyla çalışıyorsa programı yeniden açacak komutu
`dalga_yeniden_acma_komutu` ile verin; Python dosyası bunu kendisi yapar. Yazdığınız bağlantıyı [katkı](../CONTRIBUTING.md) olarak göndermenizi isteriz.

## İşlevler

| İş | C | Python | C# | Node.js | Rust |
|---|---|---|---|---|---|
| Başlat | `dalga_baslat` | `baslat` | `Baslat` | `baslat` | `baslat` |
| Paylaşım bilgisi | `dalga_bildirim` | `bildirim` | `Bildirim` | `bildirim` | `bildirim` |
| Paylaşımı aç/kapat | `dalga_paylasim` | `paylasim` | `Paylasim` | `paylasim` | `paylasim` |
| Yükleme sınırı (KiB/sn) | `dalga_yukleme_siniri` | `yukleme_siniri` | `YuklemeSiniri` | `yuklemeSiniri` | `yukleme_siniri` |
| Durum | `dalga_durum` | `durum` | `DurumJson` | `durum` | `durum` |
| Kurulmaya hazır mı? | `dalga_hazir` | `hazir` | `Hazir` | `hazir` | `hazir` |
| Kur ve yeniden aç | `dalga_yeniden_baslat` | `yeniden_baslat` | `YenidenBaslat` | `yenidenBaslat` | `yeniden_baslat` |
| Program kapanıyor | `dalga_kapat` | kendiliğinden | kendiliğinden | kendiliğinden | `kapat` |

Yükleme sınırı başlangıçta 1024 KiB/sn'dir; 0 sınırsız demektir.

## Durum alanları

| Alan | Anlamı |
|---|---|
| `durum` | `kapali`, `kontrol`, `guncel`, `bekliyor` (sırası gelmedi), `iniyor`, `hazir` (kapanınca kurulacak) ya da `hata` |
| `surum`, `yeni_surum`, `notlar`, `acil` | Kurulu sürüm; gelen sürüm, notları ve acil olup olmadığı |
| `inen`, `toplam` | İndirme çubuğu için bayt |
| `sunucudan`, `kullanicilardan`, `gonderilen` | Nereden kaç bayt indi, başkalarına kaç bayt gönderildi |
| `bagli` | Şu an bağlı olunan kullanıcı sayısı |
| `paylasim`, `bildirim` | Paylaşım açık mı; boş değilse kullanıcıya gösterilmesi gereken metin |
| `hata` | Bir şey ters gittiyse nedeni |
