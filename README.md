<p align="center">
  <img src="docs/gorsel/afis.svg" alt="Dalga: güncellemeyi kullanıcılar birbirine dağıtır" width="100%">
</p>

<p align="center">
  <a href="https://github.com/lofnyy/dalga/releases/latest"><img alt="Son sürüm" src="https://img.shields.io/github/v/release/lofnyy/dalga?label=s%C3%BCr%C3%BCm&color=2b8f8d"></a>
  <a href="https://github.com/lofnyy/dalga/actions/workflows/test.yml"><img alt="Testler" src="https://img.shields.io/github/actions/workflow/status/lofnyy/dalga/test.yml?branch=main&event=push&label=testler"></a>
  <img alt="Windows, Linux ve macOS" src="https://img.shields.io/badge/Windows_%7C_Linux_%7C_macOS-1f3d55">
  <a href="LICENSE"><img alt="Lisans: MIT" src="https://img.shields.io/badge/lisans-MIT-1f3d55"></a>
</p>

<p align="center">
  <a href="#hızlı-başlangıç">Hızlı başlangıç</a> ·
  <a href="docs/entegrasyon.md">Dil rehberleri</a> ·
  <a href="docs/yayinlama.md">Yayınlama ve sunucu</a> ·
  <a href="docs/nasil-calisir.md">Nasıl çalışır?</a> ·
  <a href="https://github.com/lofnyy/dalga/releases/latest">İndir</a>
</p>

Dalga, programınızın **içine gömülen** bir güncelleyicidir. Yeni sürümü sunucunuzdan yalnızca küçük bir grup indirir; geri kalan
herkes torrent gibi birbirinden alır.

- **Kullanıcı hiçbir şey yüklemez.** Programınızın yanında tek bir dosya durur; Windows'ta 774 KB'lik `dalga.dll`.
- **Her dilde çalışır.** Python, C#, Unity, Node.js, C, C++ ve Rust için hazırdır; C işlevi çağırabilen diğer diller de kullanabilir.
- **Gelen her parça denetlenir.** SHA-256'sı imzalı listedekiyle tutmayan veri diske yazılmaz.
- **Yalnızca değişen kısım iner.** Büyük bir dosyanın küçük bir yeri değiştiyse dosyanın tamamı indirilmez.
- **Fark edilmez.** Boştayken işlemciyi kullanmaz, belleğe 2 MB ekler ve programın açılışını 20 milisaniye uzatır (Windows'ta ölçüldü).
- **İnterneti tıkamaz.** Kullanıcının hattı dolmaya başlayınca yükleme kendiliğinden yavaşlar.
- **Yarım kalan kurulum programı bozmaz.** Elektrik kesilse bile program ya eski ya yeni sürümüyle açılır.

## Hızlı başlangıç

**1. İndirin.** [Releases](https://github.com/lofnyy/dalga/releases/latest) sayfasından `dalga-<sürüm>.zip` dosyasını alın;
kütüphane, dil dosyaları ve `dalga-yayinci` uygulaması içindedir. Uygulama yalnızca sizde durur, kullanıcılarınıza vermezsiniz.

**2. Anahtarınızı üretin** (bir kez):

```
dalga-yayinci anahtar
```

Ekrana yazdığı açık anahtarı programınızın koduna koyacaksınız. `dalga.secret` dosyası güncellemelerinizi imzalar: yedekleyin ve
kimseye vermeyin.

**3. Programınıza ekleyin.** `dalga.dll` ile dilinizin dosyasını programınızın yanına koyup programın başında çağırın. Python'da:

```python
import dalga

dalga.baslat(
    "programim",                    # uygulamanızın adı
    "https://guncelle.ornek.com",   # güncelleme sunucunuz
    "ACIK_ANAHTAR",                 # 2. adımda yazan anahtar
)
metin = dalga.bildirim()
if metin:
    goster(metin)                   # paylaşım bilgisini gösterin
```

Güncelleme arkada iner ve program kapanınca kurulur. "Şimdi güncelle" düğmesi koymak isterseniz `dalga.yeniden_baslat()` çağırır.

**4. Yayınlayın.** Kullanıcıya vereceğiniz klasörü gösterin; yeni sürümde yalnızca numarayı değiştirin:

```
dalga-yayinci yayinla ./Derleme --uygulama programim --surum 1.0.0
```

**5. Sunucuyu açın.** Oluşan `data` klasörünün yanında çalıştırın:

```
dalga-yayinci sunucu
```

Sunucunuz olmadan da [kendi bilgisayarınızda deneyebilirsiniz](docs/yayinlama.md#önce-kendi-bilgisayarınızda-deneyin).

## Diller

| | Eklenecek dosya | Rehber |
|---|---|---|
| **Python** (PyInstaller dahil) | `python/dalga.py` | [Python](docs/entegrasyon.md#python) |
| **C#** (.NET 5+, .NET Framework 4.5+) | `csharp/Dalga.cs` | [C#](docs/entegrasyon.md#c) |
| **Unity** 2021.3+ (Mono, IL2CPP) | `dalga-unity-<sürüm>.tgz` | [Unity](docs/entegrasyon.md#unity) |
| **Node.js**, Electron | `node/dalga.js` | [Node.js](docs/entegrasyon.md#nodejs-ve-electron) |
| **C, C++** | `c/dalga.h` | [C/C++](docs/entegrasyon.md#c-ve-c) |
| **Rust** | `dalga` crate'i | [Rust](docs/entegrasyon.md#rust) |

## Nasıl çalışır?

<img src="docs/gorsel/adimlar.svg" alt="1: sunucu ilk gruba verir. 2: ilk grup paylaşır. 3: herkes birbirinden alır." width="100%">

1. Yeni sürümü önce, **programı en çok açık tutan ve en çok paylaşan** küçük bir grup sunucudan indirir.
2. Bu grup parçaları diğer kullanıcılara verir.
3. Herkes elindeki parçaları birbirinden tamamlar. Kullanıcılardan indiremeyen olursa sunucu ona da açılır.

Parçalama, bağlantı kurma, güven ve kurulumun ayrıntıları: [Nasıl çalışır?](docs/nasil-calisir.md)

## Paylaşım ve gizlilik

Paylaşım açık gelir ve kullanıcının internetini kullanır; IP adresi, bağlandığı kullanıcılarca görülebilir. Bu yüzden programınız
paylaşım bilgisini `bildirim` ile almadan kimseye dosya gönderilmez. Kullanıcı paylaşımı istediği an kapatabilir, güncellemeleri
yine alır. Ad, e-posta ya da kullanım bilgisi toplanmaz; [nerede ne tutulduğu](docs/nasil-calisir.md#gizlilik) belgede yazar.

## Denendiği yerler

| | Windows | Linux | macOS (Apple) | macOS (Intel) |
|---|:---:|:---:|:---:|:---:|
| Python, PyInstaller, Node.js, C, C# | ✅ | ✅ | ✅ | ✅ |
| Rust | ✅ | ✅ | ✅ | ✅ |
| Unity 6 (IL2CPP) | ✅ | | | |
| Electron | | | | |

İlk iki satırı GitHub Actions her değişiklikte (Apple işlemcili Mac'te her sürümde) dener: gerçek programlar açılır, güncellenir ve yeni
sürümleriyle geri gelir. Unity elle denendi. Boş olanlar için kod hazır ama henüz denenmedi.

**Gerçek internette:** GitHub'ın birbirinden ayrı beş makinesinde (3 Linux, Windows, Mac) 40 MB'lik bir güncelleme 11 saniyede herkese
ulaştı. Sunucu dosyayı yalnızca bir kez gönderdi, kalan dört kopyayı kullanıcılar birbirine verdi. Ev bağlantılarında süre, kullanıcıların
yükleme hızına bağlıdır.

## Sınırlar

- Desteklenen sistemler: 64 bit Windows 10 ve sonrası, glibc 2.28 ve sonrasını kullanan 64 bit Linux (Ubuntu 20.04, Debian 10...), Apple ve
  Intel işlemcili Mac. Mobil ve konsol desteklenmez.
- Kütüphane Linux'ta HTTPS'i de kendi içinde taşıdığı için 2,9 MB, macOS'ta iki işlemci türünü birden içerdiği için 2,3 MB'tır.
- macOS'ta `.app` paketi içindeki programlar denenmedi. İmzalı bir paketin imzası, içindeki dosyalar değişince bozulur.
- Program klasörü yazılabilir olmalıdır. `Program Files` uygun değildir, `%LOCALAPPDATA%\Programs` uygundur.
- Aktarma sunucusu yoktur. İki kullanıcı da mobil internetteyse birbirine bağlanamaz; başkalarından ya da sunucudan indirir.
- Kullanıcılar arasındaki veri imzalıdır ama şifreli değildir.
- Windows'ta kurulumu, kütüphanenin bir kopyası `rundll32.exe` ile yapar. Bazı virüs programları bunu şüpheli bulabilir.
- Dağıtılan dosyaların dijital imzası (Authenticode, Apple notarization) yoktur.

## Katkı

Hata bildirimi ve katkılar için [CONTRIBUTING.md](CONTRIBUTING.md), değişiklikler için [CHANGELOG.md](CHANGELOG.md).

## Lisans

[MIT](LICENSE) © lofnyy

Kütüphanenin içindeki açık kaynak bileşenlerin lisansları, indirdiğiniz paketteki `LISANSLAR.txt` dosyasındadır. Programınızı dağıtırken bu
metinleri de verin.

<details>
<summary><b>English</b></summary>

<br>

**Dalga** ("wave") is an updater you embed in your own program. A new version is downloaded from your server only by a small group of
users: the ones who keep the program open the longest and share the most. Everyone else gets it from each other, like a torrent.

- Nothing for your users to install: one small library next to your program (774 KB on Windows).
- Works with Python, C#, Unity, Node.js, C, C++ and Rust, and with any language that can call C functions.
- Every chunk is checked against the SHA-256 in a signed manifest before it is written to disk.
- Installs are atomic: after a power cut the program starts as either the old or the new version.

The `dalga-yayinci` command line tool (keys, publishing, server) stays with you, the developer. Documentation and function names are in
Turkish; the C header [`dalga.h`](entegrasyon/c/dalga.h) lists every function.

</details>
