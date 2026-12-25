# Değişiklikler

## 0.2.0 (25 Aralık 2026)

Herkese açık ilk sürüm. Dalga, programınızın içine gömülen ve güncellemeleri kullanıcıların torrent gibi birbirine dağıttığı bir
güncelleyicidir.

### Öne çıkanlar

- **Kullanıcı hiçbir şey yüklemez.** Programın yanında tek bir kütüphane durur (Windows'ta 774 KB). Visual C++ paketi, .NET ya da
  ayrı bir güncelleme programı gerekmez.
- **Hazır dil dosyaları:** Python (PyInstaller dahil), C#, Unity, Node.js, C, C++ ve Rust.
- **Dalga dalga dağıtım:** Yeni sürümü sunucudan önce, programı en çok açık tutan ve en çok paylaşan küçük bir grup indirir; geri kalanlar
  birbirinden alır.
- **SHA-256 denetimi:** Gelen her parça, Ed25519 ile imzalanmış listeyle karşılaştırılmadan diske yazılmaz.
- **Parça parça güncelleme:** Yalnızca değişen kısımlar iner.
- **Hattı tıkamayan yükleme:** Kullanıcının bağlantısı dolmaya başlayınca yükleme yavaşlar.
- **Yarıda kalmayan kurulum:** Elektrik kesilse bile program ya eski ya yeni sürümüyle açılır. Elle değiştirilmiş dosyalar silinmez, saklanır.
- **Kullanıcıya saygı:** Paylaşım bilgisi gösterilmeden yükleme başlamaz; paylaşım istenince kapanır.
- **`dalga-yayinci`:** Anahtar üretme, sürüm yayınlama ve sunucu tek uygulamada.

### Bilinen sınırlar

- Unity yalnızca Windows'ta, elle denendi. Electron için dosya hazır ama henüz denenmedi. macOS'ta `.app`
  paketleri denenmedi. Mobil ve konsol desteklenmez.
- Aktarma sunucusu yoktur: iki kullanıcı da mobil internetteyse birbirine bağlanamaz, başkalarından ya da sunucudan indirir.
- Dosyaların dijital imzası yoktur. Windows'ta bazı virüs programları kurulumda kullanılan `rundll32.exe`'yi şüpheli bulabilir; macOS,
  indirilen `dalga-yayinci`'yi ilk açışta engelleyebilir (`xattr -d com.apple.quarantine dalga-yayinci` ile açılır).
- 1.0'a kadar işlev adları ve ağ protokolü değişebilir.
